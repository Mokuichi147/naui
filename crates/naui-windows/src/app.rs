//! The WinUI 3 `Application`-derived object.
//!
//! `Application::Start` needs not the base class itself but a composed object
//! implementing `IApplicationOverrides::OnLaunched` and a XAML metadata provider.

use std::ptr::NonNull;

use naui_core::{Error, Result, Theme};
use naui_winui3::Microsoft::UI::Xaml::Controls::XamlControlsResources;
use naui_winui3::Microsoft::UI::Xaml::Markup::XamlReader;
use naui_winui3::Microsoft::UI::Xaml::Markup::{
    IXamlMetadataProvider, IXamlMetadataProvider_Impl, IXamlMetadataProvider_Vtbl, IXamlType,
    XmlnsDefinition,
};
use naui_winui3::Microsoft::UI::Xaml::XamlTypeInfo::XamlControlsXamlMetaDataProvider;
use naui_winui3::Microsoft::UI::Xaml::{
    Application, IApplicationFactory, IApplicationOverrides, IApplicationOverrides_Impl,
    IApplicationOverrides_Vtbl, LaunchActivatedEventArgs, Style,
};
use naui_winui3::{ChildClass, Compose, CreateInstanceFn};
use windows::Foundation::PropertyValue;
use windows_core::{
    Array, ComObject, ComObjectInner, ComObjectInterface, IInspectable, IInspectable_Vtbl,
    IUnknown, IUnknownImpl, Interface, InterfaceRef, Ref, GUID, HRESULT, HSTRING,
};

use crate::ui_thread::UiThreadCell;
use crate::Ui;

pub struct App<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    provider: XamlControlsXamlMetaDataProvider,
    state: &'static UiThreadCell<Option<F>>,
    failure: &'static UiThreadCell<Option<Error>>,
    ui_state: &'static UiThreadCell<Option<Ui>>,
    theme: Theme,
}

impl<F> IApplicationOverrides_Impl for AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    fn OnLaunched(&self, _args: Ref<'_, LaunchActivatedEventArgs>) -> windows_core::Result<()> {
        let current = Application::Current()?;
        // Application.RequestedTheme は触らない。未指定時は Windows の設定に
        // 追従し、実行中の切り替えは各ウィンドウのルート要素で行う。
        //
        // WinUI 3 の Fluent なスタイル (角丸・配色・影) は
        // `XamlControlsResources` を Application.Resources へ入れて初めて
        // そろう。XAML の App.xaml を持たない naui では、ここで自分で足す。
        // これが無いと `ContentDialog` のようにテーマリソースへ強く頼る
        // コントロールが、素の見た目 (角が丸くない・影が無い) で出る。
        //
        // 見た目の上書きは足さない。枠線・角丸・余白は WinUI 3 の既定の
        // スタイル (`ButtonPadding` や `TextControlThemePadding` など) が
        // 決める。ここで上書きすると、実機の WinUI 3 アプリと見た目がずれる。
        let fluent = XamlControlsResources::new()?
            .cast::<naui_winui3::Microsoft::UI::Xaml::ResourceDictionary>()?;
        // 例外はレイアウトに関わる下限だけ。WinUI 既定の CheckBox と
        // RadioButton は MinWidth=120、ToggleSwitch は MinWidth=154
        // (`ToggleSwitchThemeMinWidth`) で、ラベルが短くても (空でも) その幅を
        // 占める。横に並べると、後ろの部品やラジオの項目の間が大きく空く。
        // naui は幅を親のレイアウトで決めるので、この下限は外して中身に
        // 沿わせる。
        let layout = XamlReader::Load(&HSTRING::from(
            r##"<ResourceDictionary xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
                <Style TargetType="CheckBox">
                    <Setter Property="MinWidth" Value="0"/>
                </Style>
                <Style TargetType="RadioButton">
                    <Setter Property="MinWidth" Value="0"/>
                </Style>
                <Style TargetType="ToggleSwitch">
                    <Setter Property="MinWidth" Value="0"/>
                </Style>
            </ResourceDictionary>"##,
        ))?
        .cast::<naui_winui3::Microsoft::UI::Xaml::ResourceDictionary>()?;
        // Fluent の既定スタイルは、XamlControlsResources が同じ型の暗黙
        // スタイルとして持っている。BasedOn の無い上書きはそれを丸ごと
        // 置き換え、WinUI に組み込みの古いテンプレートへ戻してしまう。
        // ToggleSwitch はそのテンプレートが自分で 154px を確保するので、
        // MinWidth を 0 にしても幅が縮まない。そこで各上書きの土台に、
        // Fluent の既定スタイル (`Default{型名}Style`) を据える。
        for pair in &layout {
            let Ok(style) = pair.Value()?.cast::<Style>() else {
                continue;
            };
            let target = style.TargetType()?.Name.to_string();
            let name = target.rsplit('.').next().unwrap_or(&target);
            let key = PropertyValue::CreateString(&HSTRING::from(format!("Default{name}Style")))?;
            if let Ok(base) = fluent.Lookup(&key).and_then(|base| base.cast::<Style>()) {
                style.SetBasedOn(&base)?;
            }
        }
        // 後から足したものが勝つ。naui の上書きは Fluent の後に置く。
        let merged = current.Resources()?.MergedDictionaries()?;
        merged.Append(&fluent)?;
        merged.Append(&layout)?;
        let Some(build) = self.this.state.with_mut_cross_thread(|build| build.take()) else {
            return Ok(());
        };
        let ui = Ui::new(self.this.theme, self.this.ui_state);
        // 通知を押して起動されたなら、その識別子を on_activate が付くまで取っておく。
        crate::desktop_notifications::take_launch(&ui.tasks());
        if let Err(error) = build(&ui) {
            self.this
                .failure
                .with_mut_cross_thread(|slot| *slot = Some(error));
            // 組み立ての途中でウィンドウができていることがあるので、
            // 畳む前の後始末ごと `Ui::quit` に任せる。
            ui.quit();
        } else {
            self.this.ui_state.with_mut_cross_thread(|slot| {
                *slot = Some(ui);
            });
        }
        Ok(())
    }
}

impl<F> IXamlMetadataProvider_Impl for AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    fn GetXamlType(
        &self,
        r#type: &naui_winui3::Windows::UI::Xaml::Interop::TypeName,
    ) -> windows_core::Result<IXamlType> {
        self.this.provider.GetXamlType(r#type)
    }

    fn GetXamlTypeByFullName(&self, full_name: &HSTRING) -> windows_core::Result<IXamlType> {
        self.this.provider.GetXamlTypeByFullName(full_name)
    }

    fn GetXmlnsDefinitions(&self) -> windows_core::Result<Array<XmlnsDefinition>> {
        self.this.provider.GetXmlnsDefinitions()
    }
}

#[repr(C)]
pub struct AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    identity: &'static IInspectable_Vtbl,
    overrides: &'static IApplicationOverrides_Vtbl,
    metadata: &'static IXamlMetadataProvider_Vtbl,
    this: App<F>,
    count: windows_core::imp::WeakRefCount,
}

impl<F> AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    const VTABLE_IDENTITY: IInspectable_Vtbl = IInspectable_Vtbl::new::<Self, Application, 0>();
    const VTABLE_OVERRIDES: IApplicationOverrides_Vtbl =
        IApplicationOverrides_Vtbl::new::<Self, -1>();
    const VTABLE_METADATA: IXamlMetadataProvider_Vtbl =
        IXamlMetadataProvider_Vtbl::new::<Self, -2>();
    fn into_outer(this: App<F>) -> Self {
        Self {
            identity: &Self::VTABLE_IDENTITY,
            overrides: &Self::VTABLE_OVERRIDES,
            metadata: &Self::VTABLE_METADATA,
            this,
            count: windows_core::imp::WeakRefCount::new(),
        }
    }
}

impl<F> IUnknownImpl for AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    type Impl = App<F>;

    fn get_impl(&self) -> &Self::Impl {
        &self.this
    }

    fn get_impl_mut(&mut self) -> &mut Self::Impl {
        &mut self.this
    }

    fn into_inner(self) -> Self::Impl {
        self.this
    }

    fn AddRef(&self) -> u32 {
        self.count.add_ref()
    }

    unsafe fn Release(self_: *mut Self) -> u32 {
        let remaining = (*self_).count.release();
        if remaining == 0 {
            drop(Box::from_raw(self_));
        }
        remaining
    }

    fn is_reference_count_one(&self) -> bool {
        self.count.is_one()
    }

    fn to_object(&self) -> ComObject<Self::Impl> {
        self.count.add_ref();
        unsafe { ComObject::from_raw(NonNull::from(self)) }
    }

    unsafe fn GetTrustLevel(&self, value: *mut i32) -> HRESULT {
        if value.is_null() {
            return HRESULT(-2147467261);
        }
        *value = 0;
        HRESULT(0)
    }

    unsafe fn QueryInterface(
        &self,
        iid: *const GUID,
        interface: *mut *mut std::ffi::c_void,
    ) -> HRESULT {
        if iid.is_null() || interface.is_null() {
            return HRESULT(-2147467261);
        }

        let iid = *iid;
        let interface_ptr =
            if iid == <IInspectable as Interface>::IID || iid == <IUnknown as Interface>::IID {
                &self.identity as *const _ as *const std::ffi::c_void
            } else if IApplicationOverrides_Vtbl::matches(&iid) {
                &self.overrides as *const _ as *const std::ffi::c_void
            } else if IXamlMetadataProvider_Vtbl::matches(&iid) {
                &self.metadata as *const _ as *const std::ffi::c_void
            } else if iid == <windows_core::imp::IMarshal as Interface>::IID {
                return windows_core::imp::marshaler(
                    self.to_interface::<IInspectable>().into(),
                    interface,
                );
            } else {
                std::ptr::null()
            };

        *interface = interface_ptr as *mut std::ffi::c_void;
        if interface_ptr.is_null() {
            HRESULT(-2147467262)
        } else {
            self.count.add_ref();
            HRESULT(0)
        }
    }
}

impl<F> ComObjectInterface<IInspectable> for AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    fn as_interface_ref(&self) -> InterfaceRef<'_, IInspectable> {
        unsafe { std::mem::transmute(&self.identity) }
    }
}

impl<F> ComObjectInterface<IUnknown> for AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    fn as_interface_ref(&self) -> InterfaceRef<'_, IUnknown> {
        unsafe { std::mem::transmute(&self.identity) }
    }
}

impl<F> ComObjectInterface<IApplicationOverrides> for AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    fn as_interface_ref(&self) -> InterfaceRef<'_, IApplicationOverrides> {
        unsafe { std::mem::transmute(&self.overrides) }
    }
}

impl<F> ComObjectInterface<IXamlMetadataProvider> for AppImpl<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    fn as_interface_ref(&self) -> InterfaceRef<'_, IXamlMetadataProvider> {
        unsafe { std::mem::transmute(&self.metadata) }
    }
}

impl<F> ComObjectInner for App<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    type Outer = AppImpl<F>;

    fn into_object(self) -> ComObject<Self> {
        let boxed = Box::new(AppImpl::into_outer(self));
        unsafe { ComObject::from_raw(NonNull::new_unchecked(Box::into_raw(boxed))) }
    }
}

impl<F> From<App<F>> for IInspectable
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    fn from(app: App<F>) -> Self {
        ComObject::new(app).into_interface()
    }
}

impl<F> ChildClass for App<F>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    type BaseType = Application;
    type FactoryInterface = IApplicationFactory;

    fn create_interface_fn(
        vtable: &<Self::FactoryInterface as Interface>::Vtable,
    ) -> CreateInstanceFn {
        vtable.CreateInstance
    }

    fn identity_vtable(vtable: &mut Self::Outer) -> &mut &'static IInspectable_Vtbl {
        &mut vtable.identity
    }

    fn ref_count(vtable: &Self::Outer) -> &windows_core::imp::WeakRefCount {
        &vtable.count
    }

    fn into_outer(self) -> Self::Outer {
        AppImpl::into_outer(self)
    }
}

pub(crate) fn compose<F>(
    state: &'static UiThreadCell<Option<F>>,
    failure: &'static UiThreadCell<Option<Error>>,
    ui_state: &'static UiThreadCell<Option<Ui>>,
    theme: Theme,
) -> windows_core::Result<Application>
where
    F: FnOnce(&Ui) -> Result<()> + 'static,
{
    XamlControlsXamlMetaDataProvider::Initialize()?;
    let provider = XamlControlsXamlMetaDataProvider::new()?;
    Compose::compose(App {
        provider,
        state,
        failure,
        ui_state,
        theme,
    })
}
