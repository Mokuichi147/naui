//! Linux: frames rendered offscreen and shown by a small GTK widget as
//! `GdkTexture`s.
//!
//! GTK 4 has no native child windows, so a wgpu surface cannot be placed among GTK
//! widgets. Each frame is drawn into a wgpu texture, copied back into memory and
//! handed to GTK as a `GdkMemoryTexture`, which GTK's renderer composites with the
//! rest of the window. The widget draws the texture over its whole allocation and
//! asks for no size of its own (a `GtkPicture` would ask for the texture's size,
//! which is the physical size, and grow the layout on each resize).
//!
//! The README explains why this is used instead of a `GtkGLArea` with wgpu's GL
//! backend.

use std::cell::RefCell;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use naui::{HostSize, NativeHost};

use crate::{Error, Gpu};

// glib のサブクラス化マクロが `unsafe impl` を作るため、この中だけ許可する。
#[allow(unsafe_code)]
mod imp {
    use std::cell::RefCell;

    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk::{gdk, graphene};

    #[derive(Default)]
    pub struct FrameWidget {
        pub(super) texture: RefCell<Option<gdk::Texture>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FrameWidget {
        const NAME: &'static str = "NauiWgpuFrame";
        type Type = super::FrameWidget;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for FrameWidget {}

    impl WidgetImpl for FrameWidget {
        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let (width, height) = (widget.width(), widget.height());
            if width <= 0 || height <= 0 {
                return;
            }
            if let Some(texture) = self.texture.borrow().as_ref() {
                snapshot.append_texture(
                    texture,
                    &graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
                );
            }
        }
    }
}

glib::wrapper! {
    /// Shows the last frame over its whole allocation.
    pub struct FrameWidget(ObjectSubclass<imp::FrameWidget>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FrameWidget {
    fn imp(&self) -> &imp::FrameWidget {
        gtk::subclass::prelude::ObjectSubclassIsExt::imp(self)
    }

    fn set_texture(&self, texture: gdk::Texture) {
        *self.imp().texture.borrow_mut() = Some(texture);
        self.queue_draw();
    }
}

/// The buffer frames are copied back through, kept between frames of one size.
struct Readback {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    bytes_per_row: u32,
}

pub(crate) struct Target {
    widget: FrameWidget,
    readback: RefCell<Option<Readback>>,
}

impl Target {
    pub(crate) fn new(host: &NativeHost) -> naui::Result<Self> {
        let widget: FrameWidget = glib::Object::new();
        if !host.backend().set_hosted_widget(Some(&widget)) {
            return Err(naui::Error::new(
                "place the frame widget",
                "the host did not take it",
            ));
        }
        Ok(Self {
            widget,
            readback: RefCell::new(None),
        })
    }

    pub(crate) fn default_backends() -> wgpu::Backends {
        wgpu::Backends::PRIMARY | wgpu::Backends::GL
    }

    pub(crate) async fn instance(descriptor: wgpu::InstanceDescriptor) -> wgpu::Instance {
        wgpu::Instance::new(descriptor)
    }

    /// No surface: frames are drawn offscreen.
    pub(crate) fn create_surface(
        &self,
        _instance: &wgpu::Instance,
    ) -> Result<Option<wgpu::Surface<'static>>, Error> {
        Ok(None)
    }

    pub(crate) fn resize(&self, _size: HostSize) {}

    pub(crate) fn configured(&self, _surface: &wgpu::Surface<'static>, _size: HostSize) {}

    /// Copies `texture` back into memory and shows it as a `GdkMemoryTexture`.
    pub(crate) fn present(&self, gpu: &Gpu, texture: &wgpu::Texture, _size: HostSize) {
        let size = (texture.width(), texture.height());
        let mut readback = self.readback.borrow_mut();
        if readback
            .as_ref()
            .is_none_or(|readback| readback.size != size)
        {
            let bytes_per_row = (size.0 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("naui-wgpu readback"),
                size: u64::from(bytes_per_row) * u64::from(size.1),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            *readback = Some(Readback {
                buffer,
                size,
                bytes_per_row,
            });
        }
        let Some(readback) = readback.as_ref() else {
            return;
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("naui-wgpu readback"),
            });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(readback.bytes_per_row),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        let slice = readback.buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        if let Err(error) = gpu.device.poll(wgpu::PollType::wait_indefinitely()) {
            eprintln!("naui-wgpu: failed to wait for the frame: {error}");
            return;
        }
        let bytes = match slice.get_mapped_range() {
            Ok(mapped) => glib::Bytes::from(&mapped[..]),
            Err(error) => {
                eprintln!("naui-wgpu: failed to read the frame: {error}");
                readback.buffer.unmap();
                return;
            }
        };
        readback.buffer.unmap();
        let frame = gdk::MemoryTexture::new(
            size.0 as i32,
            size.1 as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &bytes,
            readback.bytes_per_row as usize,
        );
        self.widget.set_texture(frame.upcast());
    }

    /// The widget the frames are shown in (for tests).
    #[allow(dead_code)]
    pub(crate) fn widget(&self) -> &FrameWidget {
        &self.widget
    }
}
