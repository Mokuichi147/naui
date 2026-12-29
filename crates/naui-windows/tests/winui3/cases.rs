//! The body of the behavior checks. Compiled only on Windows (see
//! `tests/winui3.rs`).

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use naui_core::{
    Align, Bitmap, ButtonRole, Color, Gradient, GridCell, LayoutDirection, MenuItem, MenuSpec,
    Orientation, Point, Rect, Result, RichText, ScrollPolicy, Shortcut, SidebarItem,
    SidebarSection, Sizing, TextColor, TextStyle, Theme, ToolbarIcon, WindowPlacement, WindowState,
    DEFAULT_SIDEBAR_WIDTH,
};
use naui_windows::{run_for_test, MenuEntry, Ui, Widget};

use crate::automation;
use naui_winui3::Microsoft::UI::Windowing::TitleBarTheme;
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    Border, Button as XamlButton, CalendarView, CalendarViewSelectionMode, Canvas as XamlCanvas,
    CheckBox as XamlCheckBox, ComboBox as XamlComboBox, Grid, Image as XamlImage, InfoBar,
    ListView, ListViewItem, MenuFlyoutItem, ProgressRing, ScrollViewer, Slider as XamlSlider,
    StackPanel, TextBlock, TextBox, ToggleSwitch,
};
use naui_winui3::Microsoft::UI::Xaml::Documents::{Hyperlink, Inline, Run};
use naui_winui3::Microsoft::UI::Xaml::Media::Imaging::{BitmapImage, SvgImageSource};
use naui_winui3::Microsoft::UI::Xaml::Media::SolidColorBrush;
use naui_winui3::Microsoft::UI::Xaml::{
    Application, DependencyProperty, ElementTheme, FrameworkElement, GridUnitType,
    HorizontalAlignment, RoutedEventHandler, Style, UIElement, VerticalAlignment, Visibility,
};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Win32::Foundation::{CLIPBRD_E_CANT_OPEN, E_NOINTERFACE};
use windows::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
use windows_core::{Interface, HSTRING};

/// One test case.
type Case = (&'static str, fn(&Ui) -> Result<()>);

/// The order to run in. Cases that create windows are put last, so they run after
/// the other cases' results are in (in environments without a screen, this is where
/// things break first).
const CASES: &[Case] = &[
    ("ボタンのクリックがクロージャへ届く", button_click),
    (
        "click が利用者の操作と同じく通知し、無効なら何もしない",
        clicks_notify_like_the_user,
    ),
    (
        "ボタンのラベルがネイティブと往復する",
        button_label_round_trips,
    ),
    (
        "ボタンの役割が AccentButtonStyle へ写り、既定へ戻せる",
        button_role_maps_to_accent_style,
    ),
    (
        "チェックボックスが反転し新しい値を通知する",
        checkbox_toggle,
    ),
    (
        "スイッチが切り替わり新しい値を通知する",
        toggle_switches_and_notifies,
    ),
    ("文字列がネイティブと往復する (日本語含む)", text_round_trip),
    ("ラベルの文字列がネイティブと往復する", label_round_trips),
    (
        "ラベルの段階と役割が type ramp とテーマリソースへ写る",
        label_style_and_color_map_to_the_type_ramp,
    ),
    (
        "見出しとラベルの文字が役割の色になり、無効の間は外れる",
        text_colors_reach_headings_and_labels,
    ),
    (
        "選べない行の本文は無効の色になり、選べる行は違う色のまま",
        label_disabled_is_dimmed,
    ),
    ("スライダーが範囲でクランプされる", slider_clamp),
    ("進捗バーが 0..1 に収まる", progress_clamp),
    (
        "コンボボックスの選択がネイティブと往復する",
        combo_box_selection_round_trips,
    ),
    (
        "カレンダーが単一選択の CalendarView になり、値が往復して時刻を保つ",
        calendar_value_round_trips,
    ),
    (
        "カレンダーの範囲が MinDate / MaxDate へ届き、外の日は端で止まる",
        calendar_stays_inside_the_range,
    ),
    (
        "ラジオグループの選択が 1 つだけ点いて通知する",
        radio_group_selects_one,
    ),
    (
        "ツリーの行が中身を行の幅いっぱいに置く",
        tree_rows_stretch_their_content,
    ),
    (
        "スタックの寄せ方が幅の Fill を壊さない",
        stack_alignment_keeps_fill_width,
    ),
    (
        "スタックの寄せ方がサイズ変更で維持される",
        stack_alignment_survives_sizing,
    ),
    (
        "スクロールの非スクロール軸が内容を広げる",
        scroll_stretches_non_scrolling_content,
    ),
    (
        "スクロール内容の Stretch がサイズ変更で維持される",
        scroll_stretch_survives_sizing,
    ),
    (
        "区切り線がテーマの線色の Border になり、引いた向きいっぱいに伸びる",
        separator_is_a_themed_border_line,
    ),
    (
        "グループが見出しとカードになり、カードの中に中身を広げる",
        group_puts_a_heading_above_a_card,
    ),
    (
        "親への追加失敗がレイアウト状態を汚さない",
        failed_parent_operations_keep_layout_state,
    ),
    (
        "Grid への追加失敗が既存の配置を汚さない",
        failed_grid_attach_keeps_existing_state,
    ),
    (
        "利用者の Tag をレイアウトが上書きしない",
        layout_preserves_user_tag,
    ),
    (
        "Stack から外すと配置を次の親へ戻せる",
        removing_stack_child_restores_alignment,
    ),
    (
        "コンテナから外した子に揃えのローカル値を残さない",
        removed_child_leaves_no_local_alignment,
    ),
    ("スタックが子を生かし続ける", stack_keeps_children),
    (
        "スタックの主軸の Fill は Star の行、それ以外と隠した子は行を持たない",
        stack_gives_fill_children_star_tracks,
    ),
    (
        "スタックから外した子は行の番号を次の親へ持ち越さない",
        removing_stack_child_resets_its_track,
    ),
    (
        "スタックの向きを変えると最初からその向きで作ったのと同じ行と配置になる",
        stack_switches_orientation,
    ),
    (
        "Grid で結合していた子をスタックへ移すと結合が外れる",
        grid_span_does_not_follow_into_a_stack,
    ),
    (
        "Grid のマスの縦の寄せ方は set_sizing のあとも残り、外すと残らない",
        grid_cell_placement_follows_the_child,
    ),
    (
        "Grid から外した上限付き Fill の子もマスの配置を残さない",
        removing_capped_grid_child_resets_placement,
    ),
    (
        "リストに行の起動と文脈メニューの受け口を付けられる",
        list_accepts_row_activate_and_context_menu,
    ),
    (
        "リストの行をドラッグで並べ替えると選択がついてくる",
        list_drag_rows_moves_rows_and_selection,
    ),
    (
        "リストの行を実際のマウスのドラッグで並べ替えられる",
        list_reorder_by_a_real_drag,
    ),
    (
        "リストの行を Alt + Shift + 上下で並べ替えられる",
        list_reorder_by_keyboard,
    ),
    (
        "組み立てる行のリストも窓を絞ったまま並べ替えられる",
        list_reorder_with_row_builder,
    ),
    (
        "行の多いリストが見えている行だけを組み立てる",
        list_builds_only_the_rows_it_needs,
    ),
    (
        "リストの組み立てる範囲が表示位置へ付いてくる",
        list_rows_follow_scrolling,
    ),
    (
        "行を組み立てる関数の中で行を差し替えても新しい行にそろう",
        list_builder_can_replace_the_rows,
    ),
    (
        "窓に残る行は作り直さず、中のコントロールがフォーカスを失わない",
        list_keeps_rows_that_stay_in_the_window,
    ),
    (
        "行を組み立てる関数の中の refresh は組み立てをやり直す",
        list_refresh_inside_the_builder_starts_over,
    ),
    (
        "選択を動かすキーはリストの選べない行を飛ばし、Ctrl は止まれる",
        list_keys_pass_over_rows_that_cannot_be_selected,
    ),
    (
        "Tab はリストの画面の中の行へ入り、次のキーで表示が飛ばない",
        list_tab_focuses_a_row_on_screen,
    ),
    (
        "Tab で入ったリストの行を外側の Scroll が見せる",
        list_tab_shows_the_row_in_the_outer_scroll,
    ),
    (
        "クリックで呼んだ focus_previous で入ったリストの行も外側の Scroll が見せる",
        list_focus_previous_from_a_click_shows_the_row_in_the_outer_scroll,
    ),
    (
        "組み立ての途中で失敗しても、残った行を管理し続ける",
        list_keeps_the_rows_a_failed_build_left,
    ),
    (
        "Page Up / Down はリストを 1 ページずつ動かす",
        list_page_keys_move_by_a_page,
    ),
    (
        "矢印キーはリストの無効の行を飛ばし、単一選択は Shift でも 1 行",
        list_arrow_keys_pass_over_disabled_rows,
    ),
    (
        "Shift の範囲選択は窓の外へ出た起点から伸びる",
        list_shift_range_keeps_its_anchor_outside_the_window,
    ),
    (
        "表の組み立ての途中で失敗しても、残った行を管理し続ける",
        table_keeps_the_rows_a_failed_build_left,
    ),
    (
        "表のセルから出た子は、移った先で新しく作った子と同じ配置になる",
        table_cell_child_carries_nothing_over,
    ),
    (
        "表のセルの中で set_sizing しても列の揃えが残り、出たあとは新しい Sizing の形になる",
        table_cell_keeps_its_alignment_through_set_sizing,
    ),
    (
        "入れられない子のある表の行は、先に置いた子を戻し、断った子に何も書かない",
        table_row_refusing_a_widget_leaves_both_as_they_were,
    ),
    (
        "画面外へスクロールして表のセルから出た子も、新しく作った子と同じ配置になる",
        table_cell_child_scrolled_out_carries_nothing_over,
    ),
    (
        "Page Up / Down は表を 1 ページずつ動かす",
        table_page_keys_move_by_a_page,
    ),
    (
        "表の Shift の範囲選択は窓の外へ出た起点から伸びる",
        table_shift_range_keeps_its_anchor_outside_the_window,
    ),
    (
        "選択を動かすキーは表の選べない行を飛ばし、Ctrl は止まれる",
        table_keys_pass_over_rows_that_cannot_be_selected,
    ),
    (
        "リストのビルダーだけが知る長い選べない行もキーで越える",
        list_keys_pass_over_long_runs_only_the_builder_knows,
    ),
    (
        "表のビルダーだけが知る長い選べない行もキーで越える",
        table_keys_pass_over_long_runs_only_the_builder_knows,
    ),
    (
        "高さの違う行でもリストの窓の再計算は止まる",
        list_window_settles_with_rows_of_many_heights,
    ),
    (
        "高さの違う行でも表の窓の再計算は止まる",
        table_window_settles_with_rows_of_many_heights,
    ),
    (
        "高さの違うリストの行のフォーカスは実際の位置で決まる",
        list_focus_follows_the_real_place_of_rows,
    ),
    (
        "高さの違う表の行のフォーカスは実際の位置で決まる",
        table_focus_follows_the_real_place_of_rows,
    ),
    (
        "高さの違うリストの行でも Page は 1 画面ずつ動く",
        list_page_keys_go_by_the_real_height_of_rows,
    ),
    (
        "高さの違う表の行でも Page は 1 画面ずつ動く",
        table_page_keys_go_by_the_real_height_of_rows,
    ),
    (
        "スクロールのあとリストの行の余白を Shift クリックできる",
        list_shift_click_in_the_margin_after_a_scroll,
    ),
    (
        "スクロールのあと表の行の余白を Shift クリックできる",
        table_shift_click_in_the_margin_after_a_scroll,
    ),
    (
        "スクロールのあと自前の内容の行をクリックで選べる",
        list_custom_rows_click_after_a_scroll,
    ),
    (
        "行き来しながら自前の内容の行をクリックで選べる",
        list_custom_rows_click_while_scrolling,
    ),
    (
        "先に選べる行が無くても、リストの見えている行は組み立てたまま",
        list_keeps_its_rows_when_no_row_ahead_can_be_selected,
    ),
    (
        "先に選べる行が無くても、表の見えている行は組み立てたまま",
        table_keeps_its_rows_when_no_row_ahead_can_be_selected,
    ),
    (
        "表のフォーカスが画面の外にあっても表示が動かない",
        table_view_stays_when_the_focus_is_off_screen,
    ),
    (
        "表へ Tab で入ると画面の中の行へフォーカスが付く",
        table_tab_focuses_a_row_on_screen,
    ),
    (
        "Tab で入った表の行を外側の Scroll が見せる",
        table_tab_shows_the_row_in_the_outer_scroll,
    ),
    (
        "クリックで呼んだ focus_previous で入った表の行も外側の Scroll が見せる",
        table_focus_previous_from_a_click_shows_the_row_in_the_outer_scroll,
    ),
    (
        "トーストが消えるとフォーカスは操作ボタンへ入る前の場所へ戻る",
        toast_puts_focus_back_where_it_came_from,
    ),
    (
        "トーストの操作ボタンを Tab と Enter で押すとフォーカスが元の場所へ戻る",
        toast_action_by_keys_puts_focus_back,
    ),
    (
        "表の行を組み立てる関数の中の refresh は組み立てをやり直す",
        table_refresh_inside_the_builder_starts_over,
    ),
    (
        "表の矢印キーは組み立てた行の端を越える",
        table_arrow_keys_go_past_the_rows_built,
    ),
    (
        "表のキーは自分でスクロールするかどうかで決まる",
        table_keys_depend_on_whether_it_scrolls,
    ),
    (
        "表の単一選択は修飾キーがあっても 1 行",
        table_single_selection_stays_one_row,
    ),
    (
        "表の窓を動かしても残る行は組み立て直さない",
        table_keeps_rows_that_stay_in_the_window,
    ),
    (
        "表の行を組み立てる関数の中で行を差し替えられる",
        table_builder_can_replace_the_rows,
    ),
    (
        "行の多いリストで指定より高い行があっても窓の位置がずれない",
        list_rows_taller_than_the_height_set_keep_the_window_right,
    ),
    (
        "行の多いリストで画面の外の選択が残る",
        list_keeps_the_selection_outside_the_window,
    ),
    (
        "リストは画面に載る前に選んだ行を載ってから選んで見せる",
        list_shows_the_selection_set_before_it_is_on_screen,
    ),
    (
        "ツリーの複数選択は ListView で組み、閉じた枝の中の選択を覚える",
        tree_multiple_selection_uses_a_list_view,
    ),
    (
        "ツリーの複数選択は、画面の外の行も ListView の選択と一致する",
        tree_multiple_selection_covers_rows_off_the_screen,
    ),
    (
        "ツリーの End・Shift・Ctrl + A は、画面に出ていない行も選ぶ",
        tree_keys_and_shift_select_rows_off_the_screen,
    ),
    (
        "表は画面に載る前に選んだ行を載ってから選んで見せる",
        table_shows_the_selection_set_before_it_is_on_screen,
    ),
    (
        "Auto の高さのリストは全行を行ごとの高さで組み立てる",
        list_auto_height_builds_every_row,
    ),
    (
        "リストの行は全行の中の位置と全行数を支援技術へ伝える",
        list_rows_report_their_place_among_all_rows,
    ),
    (
        "隠すと Visibility が Collapsed になり、戻すと Visible",
        set_visible_maps_to_visibility,
    ),
    (
        "ツールチップが ToolTipService へ届き、None で外れる",
        tooltip_maps_to_tool_tip_service,
    ),
    (
        "ビジュアルツリーに載る前はフォーカスを移せない",
        request_focus_needs_the_visual_tree,
    ),
    (
        "文字入力系の 6 つに on_key_down を付けられる",
        text_widgets_accept_key_handlers,
    ),
    (
        "ファイルを落とせるよう窓の根が AllowDrop になる",
        file_drop_makes_the_root_a_drop_target,
    ),
    (
        "子のない窓でも on_file_drop で根が AllowDrop になる",
        file_drop_works_without_a_child,
    ),
    (
        "1 行入力・パスワード入力・数値入力に on_submit を付けられる",
        text_widgets_accept_submit_handlers,
    ),
    (
        "文字入力系の 6 つに on_focus_change を付けられる",
        text_widgets_accept_focus_handlers,
    ),
    (
        "捨てた入力欄の on_focus_change の通知先が解放される",
        focus_change_handler_is_freed_with_the_widget,
    ),
    (
        "通知のクロージャが弱参照で欄自身を触れ、外して手放せば解放される",
        weak_widget_breaks_the_callback_cycle,
    ),
    (
        "タイマーが DispatcherQueue で呼ばれ、止められる",
        timers_fire_on_the_dispatcher_queue,
    ),
    (
        "不確定の進捗は値を覚えたまま帯の往復に切り替わる",
        progress_bar_switches_to_indeterminate,
    ),
    (
        "スピナーは ProgressRing で、IsActive で止まり既定の大きさを保つ",
        spinner_is_a_progress_ring,
    ),
    (
        "スピナーは広い Grid の先頭に置かれ、サイズ変更に追従する",
        spinner_starts_at_grid_cell,
    ),
    (
        "スピナーは親 Stack の Fill と向きの変更に追従する",
        spinner_follows_stack_fill,
    ),
    (
        "ウィンドウ直下のスピナーは中身の領域に追従する",
        spinner_fills_window_content,
    ),
    (
        "ウィンドウへの追加失敗はスピナーの親を変えない",
        failed_window_attach_keeps_spinner_parent,
    ),
    (
        "ウィンドウの子の Auto と固定サイズは差し替え後も保たれる",
        window_child_sizing_survives_replacement,
    ),
    (
        "別のウィンドウへ移った子の配置は古い窓を閉じても残る",
        moved_window_child_keeps_new_parent,
    ),
    (
        "ラベルを選べるようにすると IsTextSelectionEnabled が立つ",
        label_can_be_selectable,
    ),
    ("リッチテキストが Inlines になる", rich_text_builds_inlines),
    (
        "リッチテキストは表示中と同じ内容なら何もしない",
        rich_text_same_content_keeps_the_inlines,
    ),
    (
        "リッチテキストからふつうの文字へ戻せる",
        rich_text_goes_back_to_plain_text,
    ),
    ("URL として読めないものは開かない", open_url_rejects_garbage),
    (
        "未パッケージのデスクトップ通知は Settings::app_id 宛てに出る",
        desktop_notifications_go_to_the_app_id,
    ),
    (
        "読み上げ名と読み取り専用がネイティブへ届く",
        accessible_label_and_read_only,
    ),
    (
        "一覧・表・ツリーの行へ送っても選択は変わらない",
        scroll_to_row_keeps_the_selection,
    ),
    (
        "アプリの言語がウィンドウの中身に付き、中の要素が継ぐ",
        app_language_is_set_on_the_window_content,
    ),
    (
        "右から左の配置がウィンドウの中身に付き、描画面・絵・数値入力・動画は左から右のまま、タイトルバーはキャプションボタンを避ける",
        right_to_left_layout_is_set_on_the_window_content,
    ),
    (
        "ウィンドウの大きさはタイトルバーとメニューバーを除いた中身の行",
        window_size_is_the_content_row,
    ),
    (
        "短いラベルのスイッチとラジオが既定の最小幅を占めない",
        short_labels_drop_the_minimum_width,
    ),
    (
        "上限付き Fill の子はマスの横は先頭・縦は中央に置かれる",
        grid_places_a_capped_fill_child_like_an_auto_one,
    ),
    (
        "Grid に置いたあとで上限を変えても、外しても、付けても追従する",
        grid_follows_a_changed_maximum_width,
    ),
    (
        "Flow は幅が尽きたら次の行へ折り返し、高さが幅に従う",
        flow_wraps_onto_new_lines,
    ),
    (
        "Flow より広い子がいても、ほかの行は Flow の幅で揃え、Fill に配る",
        flow_lays_out_other_lines_in_its_width_beside_a_wider_child,
    ),
    (
        "Flow は子の幅の Fill だけが変わっても並べ直す",
        flow_follows_a_child_that_only_changes_its_fill,
    ),
    (
        "Flow の子を足し、差し込み、外し、ほかの入れ物にいる子は断る",
        flow_inserts_and_removes_children,
    ),
    (
        "スタックの主軸の Fill と Spacer が余りを受け取り、隠した子は間を空けない",
        stack_hands_leftover_space_to_fill_and_spacer,
    ),
    (
        "ui.window と set_size の大きさは size と同じ中身の大きさ",
        window_set_size_is_the_content_size,
    ),
    (
        "ウィンドウの位置が AppWindow と往復する",
        window_position_round_trips,
    ),
    (
        "タイトルバーのボタンがウィンドウのテーマに従う",
        title_bar_buttons_follow_the_theme,
    ),
    (
        "ウィンドウのアクティブが移ると通知される",
        window_activity_moves_between_windows,
    ),
    (
        "ウィンドウの最大化・最小化・全画面が往復し通知される",
        window_state_round_trips,
    ),
    (
        "最大化・最小化・全画面の間の位置は通常へ戻ったときの位置",
        window_position_while_not_normal,
    ),
    (
        "表示する前に頼んだ状態で表示される",
        window_state_requested_before_show,
    ),
    (
        "保存した大きさ・位置・状態は最大化や全画面の間も通常の枠を指す",
        window_placement_while_not_normal,
    ),
    (
        "保存した大きさ・位置・状態を表示する前に当てると、その枠で出る",
        window_placement_restores_before_show,
    ),
    (
        "中身の無いウィンドウも、変えた大きさを最大化の間に保存する",
        window_placement_without_child,
    ),
    (
        "大きさを変えられるかどうかが OverlappedPresenter と往復する",
        window_resizable_round_trips,
    ),
    (
        "表示する前に大きさを固定しても表示した後に効いている",
        window_resizable_requested_before_show,
    ),
    (
        "プロセスとウィンドウが Per-Monitor V2 で、倍率がウィンドウの DPI と合う",
        windows_are_per_monitor_v2_dpi_aware,
    ),
    (
        "TextArea の改行は \\n で読める",
        text_area_reports_newlines_as_lf,
    ),
    (
        "描画面の命令が Direct2D で画素になる",
        canvas_commands_become_pixels,
    ),
    (
        "描画面の文字の上端は em box の上端 (Direct2D)",
        canvas_text_top_is_the_em_box,
    ),
    (
        "描画面の切り抜き・回転・グラデーション・画像・文字幅が Direct2D で効く",
        canvas_draws_the_broader_vocabulary,
    ),
    (
        "描画面は作れない大きさの画像だけを飛ばし、後ろの命令は描く",
        canvas_skips_an_image_too_large_for_the_device,
    ),
    (
        "表示した描画面は物理画素の Composition の面に描かれる",
        canvas_draws_onto_a_composition_surface,
    ),
    (
        "描画面の役割の色が明暗に追従し、切り替えで描き直される",
        canvas_follows_light_and_dark,
    ),
    (
        "別のウィンドウへ移した描画面は移った先の XamlRoot を見る",
        canvas_follows_the_window_it_moves_to,
    ),
    (
        "捨てた描画面は XamlRoot.Changed の購読を外す",
        canvas_unsubscribes_from_the_root_when_dropped,
    ),
    (
        "ラベルの付くウィジェットが読み上げ名を持つ",
        widgets_expose_accessible_names,
    ),
    (
        "メニューバーの見出しと項目が MenuFlyout になる",
        menu_bar_menus_map_to_native,
    ),
    (
        "メニューバーの項目が経路で通知する",
        menu_bar_activation_notifies,
    ),
    (
        "メニューバーのサブメニューとチェックが MenuFlyoutSubItem と ToggleMenuFlyoutItem になる",
        menu_bar_submenus_and_checks_map_to_native,
    ),
    (
        "サイドバーが NavigationView の項目・見出し・区切りになる",
        sidebar_items_map_to_native,
    ),
    (
        "自動で畳むかを切り替えても、畳んだサイドバーは開かない",
        sidebar_auto_collapse_toggle_keeps_collapsed,
    ),
    (
        "しきい値を持つスタックが自分の幅で向きを切り替え、境目では遊びを持つ",
        stack_breakpoint_follows_its_width,
    ),
    (
        "一覧と詳細が TwoPaneView に載り、1 区画のときは戻るボタンで一覧へ戻る",
        adaptive_panes_follow_their_width,
    ),
    (
        "右から左では向きのあるアイコンとパンくずの区切りだけが裏返る",
        direction_icons_turn_in_a_right_to_left_layout,
    ),
    (
        "右から左では一覧と詳細の戻る矢印が右を向く",
        adaptive_panes_back_arrow_turns_in_a_right_to_left_layout,
    ),
    (
        "自動で畳んだサイドバーを set_collapsed で畳み直すと、広げても開かない",
        sidebar_set_collapsed_overrides_auto_expand,
    ),
    (
        "自動で畳んだサイドバーをハンバーガーで重ねて開いたまま広げても、展開に戻る",
        sidebar_overlay_open_still_expands_on_widen,
    ),
    (
        "サイドバーの選択が通し番号で往復し、select だけが通知する",
        sidebar_selection_round_trips,
    ),
    (
        "サイドバーの項目の 2 行目が淡い TextBlock になり、メニューが ContextFlyout になる",
        sidebar_item_detail_and_menu,
    ),
    (
        "日本語を含むパスの画像がパスでも file: URL でも読み込める",
        image_loads_from_japanese_path,
    ),
    (
        "画像の自然な大きさは画素の大きさで、Scroll の中でも幅に合わせて大きくならない",
        image_natural_size_is_its_pixels,
    ),
    (
        "画像がメモリ上のバイト列・画素・SVG を WinUI に読ませる",
        image_takes_bytes_pixels_and_svg,
    ),
    ("UTF-16 の SVG も SvgImageSource が開く", svg_opens_in_utf16),
    (
        "ネットワーク上の SVG・SVGZ を取ってきて出し、文書から大きさを求める",
        network_svg_takes_its_size,
    ),
    (
        "Fill の動画は Scroll の中でも表示領域の余りに収まり、縮めると付いていく",
        video_fits_the_leftover_and_follows_it,
    ),
    (
        "Fill の画像は大きくても縦の Scroll を押し広げない",
        fill_image_does_not_push_a_scroll,
    ),
    (
        "上限付き Fill の画像は上限の大きさを求める",
        capped_fill_image_asks_for_its_maximum,
    ),
    (
        "画像の高さを Auto から Fill に変えると、画素の高さを求めるのをすぐやめる",
        image_from_auto_to_fill_drops_the_pixel_height,
    ),
    (
        "スクロールの位置を測り、送れる範囲に丸めて送る",
        scroll_measures_and_moves,
    ),
    (
        "別の Stack へ移した Scroll がスクロール位置を保つ",
        moved_scroll_keeps_its_position,
    ),
    (
        "足した直後の scroll_to_end が新しい末尾へ届く",
        scroll_to_end_after_appending,
    ),
    (
        "表示前に頼んだ scroll_to_end が表示後に効く",
        scroll_to_end_before_shown,
    ),
    (
        "スクロールの通知は位置が変わったときだけ届き、通知の中の送りも届く",
        scroll_notifies_only_moves,
    ),
    (
        "行の多い表は、スクロールした先の行を組み立てる",
        table_rows_follow_scrolling,
    ),
    (
        "表の行は全行の中の位置と全行数を支援技術へ伝える",
        table_rows_report_their_place_among_all_rows,
    ),
    (
        "リスト・木・表の行は中の文字を読み上げ名として支援技術へ伝える",
        rows_are_named_after_their_text,
    ),
    (
        "行の多い表は、窓が動いてもフォーカスのある行を保つ",
        table_keeps_the_focused_row_across_rebuilds,
    ),
    (
        "行の多い表は、単一選択で Ctrl を押していても窓の外の行を残さない",
        table_single_selection_drops_rows_outside_the_window,
    ),
    (
        "編集できるコンボボックスの Enter で文字が残り、Esc で書いた値へ戻る",
        editable_combo_box_commits_and_reverts_text,
    ),
    (
        "シートの中のキーは中のウィジェットのショートカットへ届き、窓の Esc に取られない",
        sheet_keys_skip_the_window_shortcuts,
    ),
    (
        "シートとダイアログの中の欄にも on_focus_change が 1 回ずつ届く",
        crate::popup_focus::sheet_and_dialog_fields_are_told,
    ),
    (
        "ポップオーバーの中の欄にも on_focus_change が 1 回ずつ届く",
        crate::popup_focus::popover_fields_are_told,
    ),
    (
        "シートの上のポップオーバーでも on_focus_change が 1 回ずつ届く",
        crate::popup_focus::a_popover_over_a_sheet_is_told,
    ),
    (
        "文字入力系の 6 つの on_focus_change がシートとポップオーバーの中でも届く",
        crate::popup_focus::every_field_is_told_in_popups,
    ),
    (
        "シートとポップオーバーから外して捨てた欄の on_focus_change の通知先が解放される",
        crate::popup_focus::fields_leave_nothing_in_popups,
    ),
    (
        "シートとポップオーバーの中の Tab で on_focus_change が届く",
        crate::popup_focus::tab_in_popups_tells_the_fields,
    ),
    (
        "OS の優先言語を読め、WM_SETTINGCHANGE の intl で変わると知らせる",
        preferred_languages_follow_settingchange,
    ),
    (
        "別の起動から渡されたファイルと URL が on_open へ、何も無い起動が on_reopen へ届く",
        redirected_activations_reach_the_closures,
    ),
    (
        "別の起動が届くと、最小化した窓が元に戻る",
        a_redirected_launch_restores_the_minimized_window,
    ),
    (
        "ポップオーバーの向きが Flyout の Placement へ届く",
        popover_position_reaches_the_flyout,
    ),
    (
        "画面に出ていないウィジェットにはポップオーバーを開かない",
        popover_needs_a_shown_widget,
    ),
    (
        "ポップオーバーが Flyout で開き、閉じても通知せず、利用者が閉じると通知する",
        popover_opens_and_notifies_only_user_closes,
    ),
    (
        "シートの設定が ContentDialog へ届く",
        sheet_configuration_reaches_the_content_dialog,
    ),
    (
        "外さずに別の親へ入れた子を、その場で置くコンテナは断り、前の子を保つ",
        crate::moved_child::placers_refuse_a_child_with_a_parent,
    ),
    (
        "リストの行と表のセルは親の無い子だけを置き、作り直しても奪わない",
        crate::moved_child::rows_take_only_free_children,
    ),
    (
        "表示したリストでも渡しただけの子を取り返さず、後の持ち主が置く",
        crate::moved_child::rows_take_only_free_children_on_screen,
    ),
    (
        "クリップボードへ書いた画素を PNG 形式と SetBitmap で置き、透明度ごと読み戻せる",
        clipboard_round_trips_image_pixels,
    ),
    (
        "他のアプリが BMP で置いた画像も画素として読める",
        clipboard_reads_a_bmp_image,
    ),
    (
        "PNG 形式と Bitmap の両方があれば PNG 形式を読む",
        clipboard_prefers_the_png_format,
    ),
    // 順序に頼るケースがあるので、新しいものは末尾に足す。
    (
        "トーストの操作ボタンが番号を知らせ、2 つ以上は Content に並ぶ",
        toast_action_buttons_report_their_index,
    ),
    (
        "後から出したトーストは並び、High はすぐ出る",
        toast_waits_its_turn_and_high_comes_up_at_once,
    ),
    (
        "トーストの位置が InfoBar の揃えになる",
        toast_positions_become_the_alignment,
    ),
    (
        "閉じた窓に残ったトーストは次のものに場所を譲る",
        toast_in_a_closed_window_gives_way,
    ),
    (
        "トーストの click_action がそのボタンを押して通知し、出ていないときや番号が無いときは何もしない",
        toast_click_action_presses_the_button,
    ),
    (
        "request_close が on_close_request に聞き、KeepOpen なら残し、それ以外ならその窓だけ閉じる",
        window_request_close_asks_first,
    ),
    (
        "drop_files が本物のドロップと同じく自分、受け口のある祖先、窓の順に届く",
        drop_files_goes_where_a_real_drop_would,
    ),
    (
        "Canvas の send_pointer と send_wheel がハンドラへそのまま届き、on_wheel の答えを返す",
        canvas_send_pointer_reaches_the_handlers,
    ),
    (
        "FilePicker の choose が selection を替えて on_select をその場で呼び、空や無効では何もしない",
        file_picker_choose_selects_like_the_dialog,
    ),
    (
        "FileSaver の choose が書き込んで on_save を呼び、パスが無いか書けなければ on_error",
        file_saver_choose_writes_like_the_dialog,
    ),
    (
        "check_url が open_url と同じく読めない URL を断り、読めるものは開かずに通す",
        check_url_reads_without_opening,
    ),
    (
        "ツリーの set_rows は行にウィジェットを置き、選択・開閉・モード切り替え・set_items が文字の項目と同じに動く",
        tree_rows_hold_widgets,
    ),
    (
        "ツリーの行は親の無い子だけを置き、作り直しやモード切り替えで奪わない",
        crate::moved_child::tree_rows_take_only_free_children,
    ),
    // 並びに依存するケースがあるので、新しいケースは末尾に足す
    // (シャードは連続した範囲で切っている)。
    (
        "表の見出しの端を本物のマウスでドラッグすると列の幅が変わり、残りの列が余りを分ける",
        table_column_widths_follow_header_drags,
    ),
    (
        "NativeHost が SwapChainPanel を置き、大きさ・倍率・窓への出入りを伝える",
        native_host_places_a_swap_chain_panel,
    ),
    (
        "NativeHost は親のある要素を断り、差し替えと破棄で外して放す",
        native_host_lets_go_of_elements,
    ),
    (
        "Canvas の set_cursor が ProtectedCursor に InputSystemCursor を置き、Arrow で外す",
        canvas_cursor_sets_the_protected_cursor,
    ),
    (
        "ページが Frame の Page に積まれ、戻るボタンで on_back が呼ばれ、pop では呼ばれず中身を放す",
        pages_go_over_the_root_and_back,
    ),
    (
        "戻ってから Unloaded が届く前に同じ中身を積み直すと、新しいページに出て、後の Unloaded でも外れない",
        a_page_pushed_again_before_it_unloads,
    ),
    (
        "右から左ではページの戻る矢印が右を向く",
        page_back_arrow_turns_in_a_right_to_left_layout,
    ),
    (
        "右から左ではツリーの閉じた枝の山形が左を向き、開いた枝は下向きのまま",
        tree_chevrons_point_along_a_right_to_left_layout,
    ),
    (
        "アプリのアイコンが、大小それぞれ窓に付く (WM_GETICON)",
        app_icon_goes_to_the_windows,
    ),
    (
        "項目の多いツリーは画面に出ている行の中身だけを組み立て、離れたら手放す",
        tree_builds_only_the_rows_on_screen,
    ),
    (
        "利用者がツリーの枝を初めて開くと、中の行ができて 1 回だけ通知する",
        tree_makes_the_inside_of_a_branch_the_user_opens,
    ),
    (
        "ツリーの行を組み立てる関数の中から、選択・開閉・差し替えができる",
        tree_builder_can_touch_the_tree,
    ),
    (
        "選んだ行にポインターがあるまま枝を閉じて開いても落ちない",
        tree_selected_row_under_the_pointer_survives_collapsing,
    ),
    (
        "他のアプリがクリップボードを開いている間は、待ってから読み書きする",
        clipboard_waits_for_other_programs,
    ),
    (
        "リストの行のデータをほかのリストやウィジェットへ落とせる",
        rows_are_dropped_on_other_widgets,
    ),
    (
        "ツリーの項目を動かすと、中の項目・選択・開閉もついてくる",
        tree_drag_items_moves_items_and_their_state,
    ),
    (
        "データを運ぶ行も、実際のマウスのドラッグで並べ替えと受け取りができる",
        rows_with_data_by_a_real_drag,
    ),
    (
        "ツリーの項目を実際のマウスで運ぶと、離す場所に印が出て、そこへ入る",
        tree_items_by_a_real_drag,
    ),
];

fn sheet_configuration_reaches_the_content_dialog(ui: &Ui) -> Result<()> {
    use naui_core::{DialogButtons, DialogResponse};
    use naui_winui3::Microsoft::UI::Xaml::Controls::ContentDialogButton;

    let sheet = ui.sheet("新しいフォルダ")?;
    let native = sheet.native_dialog();
    assert_eq!(sheet.title(), "新しいフォルダ");
    // null の見出しは、投影では Err として返る。
    assert!(native.Title().is_ok(), "見出しが出ること");
    sheet.set_title("");
    assert!(native.Title().is_err(), "空の見出しは出さないこと");

    let field = ui.text_input("名称未設定")?;
    sheet.set_child(&field);
    let content = native
        .Content()
        .expect("Content")
        .cast::<StackPanel>()
        .expect("中身を並べる StackPanel");
    let children = content.Children().expect("Children");
    let mut found = false;
    for i in 0..children.Size().expect("Size") {
        if children.GetAt(i).ok() == Some(field.native_element()) {
            found = true;
        }
    }
    assert!(found, "中身が ContentDialog の中に入ること");

    sheet.set_buttons(
        DialogButtons::new()
            .primary("作成")
            .secondary("あとで")
            .cancel("キャンセル"),
    );
    assert_eq!(native.PrimaryButtonText().expect("主").to_string(), "作成");
    assert_eq!(
        native.SecondaryButtonText().expect("副").to_string(),
        "あとで"
    );
    assert_eq!(
        native.CloseButtonText().expect("取り消し").to_string(),
        "キャンセル"
    );
    assert_eq!(
        native.DefaultButton().expect("既定"),
        ContentDialogButton::Primary
    );

    sheet.set_button_enabled(DialogResponse::Primary, false);
    sheet.set_button_enabled(DialogResponse::Cancel, false);
    assert!(!native.IsPrimaryButtonEnabled().expect("主の有効"));
    assert!(native.IsSecondaryButtonEnabled().expect("副の有効"));
    assert!(sheet.is_button_enabled(DialogResponse::Cancel));
    // ボタンを差し替えても、有効・無効は残る。
    sheet.set_buttons(DialogButtons::new().primary("保存").cancel("やめる"));
    assert!(!native.IsPrimaryButtonEnabled().expect("主の有効"));
    sheet.set_button_enabled(DialogResponse::Primary, true);
    assert!(native.IsPrimaryButtonEnabled().expect("主の有効"));

    // 主ボタンが無ければ、取り消しが既定のボタンになる。
    sheet.set_buttons(DialogButtons::new());
    assert_eq!(
        native.DefaultButton().expect("既定"),
        ContentDialogButton::Close
    );
    assert!(!sheet.is_open());
    sheet.close();
    Ok(())
}

fn popover_position_reaches_the_flyout(ui: &Ui) -> Result<()> {
    use naui_core::PopoverPosition;
    use naui_winui3::Microsoft::UI::Xaml::Controls::Primitives::FlyoutPlacementMode;

    let popover = ui.popover()?;
    let placement = || popover.native_flyout().Placement().expect("Placement");
    assert_eq!(popover.position(), PopoverPosition::Bottom);
    assert_eq!(placement(), FlyoutPlacementMode::Bottom);
    for (position, mode) in [
        (PopoverPosition::Top, FlyoutPlacementMode::Top),
        (PopoverPosition::Left, FlyoutPlacementMode::Left),
        (PopoverPosition::Right, FlyoutPlacementMode::Right),
        (PopoverPosition::Bottom, FlyoutPlacementMode::Bottom),
    ] {
        popover.set_position(position);
        assert_eq!(popover.position(), position);
        assert_eq!(placement(), mode);
    }
    Ok(())
}

fn popover_needs_a_shown_widget(ui: &Ui) -> Result<()> {
    let popover = ui.popover()?;
    popover.set_child(&ui.label("中身")?);
    let loose = ui.button("どこにもない")?;
    popover.open(&loose);
    assert!(
        !popover.is_open(),
        "ウィンドウに無いウィジェットには開かないこと"
    );
    assert!(!popover.native_flyout().IsOpen().unwrap_or(true));
    Ok(())
}

/// The maximum time to wait for a window's elements to load, and for a flyout to
/// open or close.
const POPOVER_TIMEOUT: Duration = Duration::from_secs(3);

fn popover_opens_and_notifies_only_user_closes(ui: &Ui) -> Result<()> {
    use naui_core::PopoverPosition;
    use naui_winui3::Microsoft::UI::Xaml::Controls::Primitives::FlyoutPlacementMode;

    let window = ui.window("ポップオーバー", 360.0, 240.0)?;
    let root = ui.stack(Orientation::Horizontal)?;
    let first = ui.button("設定")?;
    let second = ui.button("表示")?;
    root.append(&first);
    root.append(&second);
    window.set_child(&root);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let button = native::<FrameworkElement>(&first);
        pump_until(POPOVER_TIMEOUT, || button.IsLoaded().unwrap_or(false));
        if !button.IsLoaded().unwrap_or(false) {
            println!("     (ウィンドウの要素が読み込まれない環境なので、確かめずに通す)");
            return;
        }

        let popover = ui.popover().expect("ポップオーバー");
        let body = ui.label("中身").expect("ラベル");
        popover.set_child(&body);
        let closed = Rc::new(Cell::new(0));
        popover.on_close({
            let closed = closed.clone();
            move || closed.set(closed.get() + 1)
        });
        let flyout = popover.native_flyout();
        assert_eq!(
            flyout.Content().ok(),
            Some(body.native_element()),
            "中身が Flyout の Content になること"
        );
        let is_open = || flyout.IsOpen().unwrap_or(false);
        let shown_at = |widget: &dyn Widget| {
            is_open() && flyout.Target().ok().as_ref() == Some(&native::<FrameworkElement>(widget))
        };
        // Flyout は閉じ終えてから `Closed` を出す。その知らせと、そのあとに出し直す分を
        // 待つ。
        let settle = || pump_until(Duration::from_millis(800), || false);

        popover.open(&first);
        assert!(popover.is_open());
        pump_until(POPOVER_TIMEOUT, || shown_at(&first));
        assert!(shown_at(&first), "Flyout が開くこと");

        // 開いたまま別のウィジェットへ移しても、閉じたことにはしない。
        popover.open(&second);
        assert!(popover.is_open());
        pump_until(POPOVER_TIMEOUT, || shown_at(&second));
        settle();
        assert!(popover.is_open(), "移したあとも開いていること");
        assert!(shown_at(&second), "移した先の横に出ること");
        assert_eq!(closed.get(), 0, "移すだけなら通知しないこと");

        // 同じウィジェットへもう一度開いても、閉じずにそのまま。
        popover.open(&second);
        assert!(shown_at(&second), "同じ場所なら閉じないこと");

        // 開いている間に向きを変えると、新しい向きで出し直す。
        popover.set_position(PopoverPosition::Right);
        pump_until(POPOVER_TIMEOUT, || {
            flyout.Placement().ok() == Some(FlyoutPlacementMode::Right) && shown_at(&second)
        });
        settle();
        assert!(popover.is_open());
        assert!(shown_at(&second), "向きを変えても開いていること");
        assert_eq!(closed.get(), 0, "向きを変えるだけなら通知しないこと");

        popover.close();
        assert!(!popover.is_open());
        assert!(!is_open(), "Flyout が閉じること");
        // 閉じ終える前に開き直しても、閉じた知らせを利用者が閉じたものと取り違えない。
        popover.open(&first);
        pump_until(POPOVER_TIMEOUT, || shown_at(&first));
        settle();
        assert!(shown_at(&first), "閉じかけから開き直せること");
        assert_eq!(closed.get(), 0, "アプリが閉じたときは通知しないこと");

        // 移している途中で閉じたら、移した先で開き直さない。
        popover.open(&second);
        popover.close();
        settle();
        assert!(!popover.is_open());
        assert!(!is_open(), "移す途中で閉じたら開き直さないこと");
        assert_eq!(closed.get(), 0);

        // 移している途中で利用者が閉じたら、開き直さずに 1 度だけ通知する。
        popover.open(&first);
        pump_until(POPOVER_TIMEOUT, || shown_at(&first));
        popover.open(&second);
        popover.dismiss();
        settle();
        assert!(!popover.is_open());
        assert!(!is_open(), "移す途中で利用者が閉じたら開き直さないこと");
        assert_eq!(closed.get(), 1, "移す途中で利用者が閉じたら通知すること");

        popover.open(&first);
        pump_until(POPOVER_TIMEOUT, || shown_at(&first));
        popover.dismiss();
        pump_until(POPOVER_TIMEOUT, || closed.get() > 1);
        settle();
        assert_eq!(closed.get(), 2, "利用者が閉じたら 1 度だけ通知すること");
        assert!(!popover.is_open());
        assert!(!is_open());

        // `on_close` の中から同じウィジェットへ開き直すと、閉じ終えたあとで出る。
        let reopened = Rc::new(Cell::new(false));
        popover.on_close({
            let popover = popover.clone();
            let first = first.clone();
            let reopened = reopened.clone();
            move || {
                if !reopened.replace(true) {
                    popover.open(&first);
                }
            }
        });
        popover.open(&first);
        pump_until(POPOVER_TIMEOUT, || shown_at(&first));
        popover.dismiss();
        pump_until(POPOVER_TIMEOUT, || reopened.get());
        pump_until(POPOVER_TIMEOUT, || shown_at(&first));
        settle();
        assert!(reopened.get());
        assert!(popover.is_open());
        assert!(shown_at(&first), "on_close から開き直せること");
        // 開き直したあとも、ふつうに閉じて開ける。
        popover.close();
        settle();
        assert!(!is_open(), "開き直したあとも閉じられること");
        popover.open(&second);
        pump_until(POPOVER_TIMEOUT, || shown_at(&second));
        assert!(shown_at(&second), "開き直したあとも開けること");
        popover.close();
        settle();
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Work to verify later. Called after the event loop has gone around once.
type Deferred = Box<dyn FnOnce() -> Result<()>>;

/// Cases whose setup and verification are one loop iteration apart.
///
/// Showing a window does not set `Window.Visible` on the spot. Whether it appeared
/// can be seen only after WinUI has gone through a round of messages. So the setup
/// shows it, and verification happens after the loop has turned.
type AsyncCase = (&'static str, fn(&Ui) -> Result<Deferred>);

const ASYNC_CASES: &[AsyncCase] = &[
    ("ウィンドウが出て、閉じると消える", window_lifecycle),
    (
        "利用者が窓を 1 枚閉じても、残りの窓は中身を持ったまま動く",
        closing_one_window_keeps_the_others,
    ),
    (
        "トーストはメニューバーの行ではなく中身の行に重なる",
        toast_overlays_the_content_below_the_menu_bar,
    ),
    (
        "サイドバーは中身の行に入り、子をその右の区画へ移す",
        sidebar_takes_the_content_row,
    ),
];

/// If it enters `Application::Start` and never returns, CI stays stuck until it gives
/// up. After allowing time for every case, it always ends. The cases sending real input
/// wait for it to arrive, and together take a few minutes.
const WATCHDOG: Duration = Duration::from_secs(600);

pub(crate) fn run() {
    std::thread::spawn(|| {
        std::thread::sleep(WATCHDOG);
        eprintln!(
            "\nnaui: {} 秒たってもアプリが終わりませんでした",
            WATCHDOG.as_secs()
        );
        std::process::exit(1);
    });

    let shard = Shard::from_env();
    let failed = Arc::new(AtomicUsize::new(0));
    let counter = failed.clone();
    let outcome = run_for_test(move |ui| {
        let mut ran = 0;
        for (index, (name, case)) in CASES.iter().enumerate() {
            if let Ok(only) = std::env::var("NAUI_ONLY") {
                if !name.contains(only.as_str()) {
                    continue;
                }
            }
            if !shard.takes(index, CASES.len()) {
                continue;
            }
            ran += 1;
            report(name, catch_unwind(AssertUnwindSafe(|| case(ui))), &counter);
        }

        // 2 段構えのケースは、まず仕込みだけ済ませる。どれも 1 秒かからないので、
        // 分けずに、ふだんと同じくほかのケースの後に走るよう、最後のシャードがまとめて受け持つ。
        let mut deferred = Vec::new();
        for (name, setup) in ASYNC_CASES {
            if std::env::var("NAUI_ONLY").is_ok() || !shard.is_last() {
                continue;
            }
            ran += 1;
            match catch_unwind(AssertUnwindSafe(|| setup(ui))) {
                Ok(Ok(check)) => deferred.push((*name, check)),
                other => report(name, other.map(|result| result.map(|_| ())), &counter),
            }
        }

        // ここで積んだ仕事は、WinUI が仕込みの間に積んだものより後ろに並ぶ。
        // 同じ DispatcherQueue なので、一巡してから呼ばれる。`run_for_test`
        // が畳む仕事を積むのはこの後なので、集計まで済ませてから終わる。
        let mut deferred = Some(deferred);
        let later = counter.clone();
        let checks = ui.tasks().channel(move |()| {
            let Some(deferred) = deferred.take() else {
                return;
            };
            for (name, check) in deferred {
                report(name, catch_unwind(AssertUnwindSafe(check)), &later);
            }
            // 結果はここで出し切る。この先はアプリの後片づけなので、そこで
            // 転んでも何が通って何が落ちたかは読める。
            println!(
                "\n{ran} 件中 {} 件成功{}",
                ran - later.load(Ordering::Relaxed),
                shard.describe(CASES.len() + ASYNC_CASES.len()),
            );
        });
        checks.send(())?;
        Ok(())
    });

    if let Err(error) = outcome {
        eprintln!("アプリを起こせませんでした: {error}");
        std::process::exit(1);
    }
    if failed.load(Ordering::Relaxed) > 0 {
        std::process::exit(1);
    }
}

/// Which part of [`CASES`] this process runs, from `NAUI_SHARD=k/n` (`k` counts from 1).
///
/// The cases cannot run in parallel in one process (the app is started only once) nor in
/// one session (real input fights over the pointer and the foreground window), so CI
/// splits them across runners instead. Each shard takes a run of [`CASES`] in a row, cut
/// into `n` equal counts, rather than every `n`-th case: the cases share one process,
/// and some of them leave state behind that the next case trips over (a case scrolling
/// a list right after the real-input key cases on another list sees its rows not move).
/// Cutting into runs keeps every case after the same case as in a full run, except the
/// first case of each shard.
///
/// Without the variable, every case runs.
#[derive(Clone, Copy)]
struct Shard {
    /// Counts from 0.
    index: usize,
    count: usize,
}

impl Shard {
    fn from_env() -> Self {
        let Ok(value) = std::env::var("NAUI_SHARD") else {
            return Self { index: 0, count: 1 };
        };
        let parsed = value.split_once('/').and_then(|(k, n)| {
            let (k, n) = (
                k.trim().parse::<usize>().ok()?,
                n.trim().parse::<usize>().ok()?,
            );
            (1..=n).contains(&k).then_some(Self {
                index: k - 1,
                count: n,
            })
        });
        parsed.unwrap_or_else(|| panic!("NAUI_SHARD は k/n (1 <= k <= n) で指定する: {value:?}"))
    }

    /// Whether case `index` of `total` falls into this shard.
    fn takes(self, index: usize, total: usize) -> bool {
        (total * self.index / self.count..total * (self.index + 1) / self.count).contains(&index)
    }

    fn is_last(self) -> bool {
        self.index + 1 == self.count
    }

    /// A note for the summary line, saying which shard ran out of how many cases in all.
    fn describe(self, total: usize) -> String {
        if self.count == 1 {
            String::new()
        } else {
            format!(
                " (シャード {}/{}、全 {total} 件のうち)",
                self.index + 1,
                self.count
            )
        }
    }
}

/// Reports one result. Counts it if it failed.
///
/// Cases' `assert!`s are caught with `catch_unwind`. Even if one fails, the rest still
/// run (the app cannot be restarted, so stopping would leave everything after it
/// unrun).
fn report(name: &str, outcome: std::thread::Result<Result<()>>, failed: &Arc<AtomicUsize>) {
    match outcome {
        Ok(Ok(())) => println!("ok   ... {name}"),
        Ok(Err(error)) => {
            println!("FAIL ... {name}: {error}");
            failed.fetch_add(1, Ordering::Relaxed);
        }
        Err(_) => {
            println!("FAIL ... {name}");
            failed.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// ------------------------------------------------------------------ 補助

/// Clicks through the same path as an actual click (the Invoke pattern).
///
/// The details of the path are in [`crate::automation`]. It goes through the peer
/// WinUI provides per control, so it is WinUI itself that raises `Click`.
fn invoke(widget: &dyn Widget) {
    automation::invoke(&widget.native_element());
}

/// Toggles on/off through the same path as an actual click (the Toggle pattern).
fn toggle(widget: &dyn Widget) {
    automation::toggle(&widget.native_element());
}

/// Selects an item through the same path as an actual selection (the SelectionItem
/// pattern).
fn select(element: &UIElement) {
    automation::select(element);
}

/// The name passed to assistive technology.
fn accessible_name(widget: &dyn Widget) -> String {
    automation::accessible_name(&widget.native_element())
}

/// Takes it out as a native control. Fails the test if the type differs.
fn native<T: Interface>(widget: &dyn Widget) -> T {
    widget
        .native_element()
        .cast::<T>()
        .expect("期待した WinUI のコントロールではありません")
}

// ------------------------------------------------------------ 各ケース

fn button_click(ui: &Ui) -> Result<()> {
    let button = ui.button("押す")?;

    let first = Rc::new(Cell::new(0));
    let counter = first.clone();
    button.on_click(move || counter.set(counter.get() + 1));
    invoke(&button);
    assert_eq!(first.get(), 1, "クリックが 1 回だけ届くこと");

    // 付け替えたら、古い通知先は外れる。
    let second = Rc::new(Cell::new(0));
    let counter = second.clone();
    button.on_click(move || counter.set(counter.get() + 1));
    invoke(&button);
    assert_eq!(first.get(), 1, "古い通知先へは届かないこと");
    assert_eq!(second.get(), 1, "新しい通知先へ届くこと");
    Ok(())
}

/// `click` on the widgets notifies as the user's click does, and does nothing while
/// disabled.
fn clicks_notify_like_the_user(ui: &Ui) -> Result<()> {
    let button = ui.button("押す")?;
    let clicks = Rc::new(Cell::new(0));
    button.on_click({
        let clicks = clicks.clone();
        move || clicks.set(clicks.get() + 1)
    });
    button.click();
    assert_eq!(clicks.get(), 1, "ボタン");
    button.set_enabled(false);
    button.click();
    assert_eq!(clicks.get(), 1, "無効なボタンは押せない");

    let checks = Rc::new(RefCell::new(Vec::new()));
    let checkbox = ui.checkbox("同意")?;
    checkbox.on_toggle({
        let checks = checks.clone();
        move |checked| checks.borrow_mut().push(checked)
    });
    checkbox.click();
    assert!(checkbox.is_checked());
    checkbox.click();
    assert!(!checkbox.is_checked());
    checkbox.set_enabled(false);
    checkbox.click();
    assert!(!checkbox.is_checked(), "無効なチェックボックスは変わらない");
    assert_eq!(*checks.borrow(), [true, false]);

    let switches = Rc::new(RefCell::new(Vec::new()));
    let toggle = ui.toggle("通知")?;
    toggle.on_toggle({
        let switches = switches.clone();
        move |on| switches.borrow_mut().push(on)
    });
    toggle.click();
    assert!(toggle.is_on());
    toggle.set_enabled(false);
    toggle.click();
    assert!(toggle.is_on(), "無効なスイッチは変わらない");
    assert_eq!(*switches.borrow(), [true]);

    let expansions = Rc::new(RefCell::new(Vec::new()));
    let expander = ui.expander("詳細")?;
    expander.on_toggle({
        let expansions = expansions.clone();
        move |expanded| expansions.borrow_mut().push(expanded)
    });
    expander.click();
    assert!(expander.is_expanded());
    expander.click();
    assert!(!expander.is_expanded());
    expander.set_enabled(false);
    expander.click();
    assert!(!expander.is_expanded(), "無効な見出しは開かない");
    assert_eq!(*expansions.borrow(), [true, false]);

    // 行き先があっても、click はブラウザを開かずに通知だけする。
    let link = ui.link("naui", "https://example.com/")?;
    let follows = Rc::new(Cell::new(0));
    link.on_click({
        let follows = follows.clone();
        move || follows.set(follows.get() + 1)
    });
    link.click();
    assert_eq!(follows.get(), 1, "リンク");
    link.set_enabled(false);
    link.click();
    assert_eq!(follows.get(), 1, "無効なリンクは押せない");
    Ok(())
}

fn button_label_round_trips(ui: &Ui) -> Result<()> {
    let button = ui.button("はじめ")?;
    assert_eq!(native_button_text(&button), "はじめ");
    button.set_text("あと");
    assert_eq!(native_button_text(&button), "あと");
    Ok(())
}

/// A button's content is a `TextBlock`. Reads the native-side text.
fn native_button_text(button: &naui_windows::Button) -> String {
    native::<XamlButton>(button)
        .Content()
        .expect("Button の中身")
        .cast::<TextBlock>()
        .expect("Button の中身は TextBlock")
        .Text()
        .expect("TextBlock の文字列")
        .to_string()
}

fn checkbox_toggle(ui: &Ui) -> Result<()> {
    let checkbox = ui.checkbox("同意する")?;
    assert!(!checkbox.is_checked(), "はじめは切れていること");

    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    checkbox.on_toggle(move |checked| sink.borrow_mut().push(checked));

    toggle(&checkbox);
    assert!(checkbox.is_checked(), "反転すること");
    assert!(
        native::<XamlCheckBox>(&checkbox)
            .IsChecked()
            .and_then(|value| value.Value())
            .unwrap_or(false),
        "ネイティブの CheckBox も点いていること"
    );

    toggle(&checkbox);
    assert!(!checkbox.is_checked(), "もう一度で戻ること");
    assert_eq!(
        seen.borrow().as_slice(),
        [true, false].as_slice(),
        "変わったあとの値が順に届くこと"
    );

    // プログラムからの `set_checked` は通知しない (4 環境で同じ約束)。
    checkbox.set_checked(true);
    assert!(checkbox.is_checked(), "点くこと");
    checkbox.set_checked(false);
    assert_eq!(
        seen.borrow().len(),
        2,
        "set_checked では on_toggle を呼ばないこと"
    );
    Ok(())
}

/// One pixel of what `pixels_for_test` returns: (blue, green, red, alpha),
/// premultiplied.
fn pixel(pixels: &(u32, u32, Vec<u8>), x: u32, y: u32) -> (u8, u8, u8, u8) {
    let (width, _, bytes) = pixels;
    let at = ((y * width + x) * 4) as usize;
    (bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3])
}

/// The columns holding any visible pixel within rows `top..bottom`.
fn inked_columns(pixels: &(u32, u32, Vec<u8>), top: u32, bottom: u32) -> Option<(u32, u32)> {
    let (width, _, _) = pixels;
    let inked: Vec<u32> = (0..*width)
        .filter(|x| (top..bottom).any(|y| pixel(pixels, *x, y).3 > 0))
        .collect();
    Some((*inked.first()?, *inked.last()?))
}

/// The drawing surface replays the `on_draw` commands with Direct2D. It is not on
/// screen here, so the same replay is drawn into an offscreen bitmap and its pixels
/// are checked: fills keep their color and opacity, dashes leave gaps, text is drawn
/// and centered on its point, and the display scale multiplies the pixels.
fn canvas_commands_become_pixels(ui: &Ui) -> Result<()> {
    let canvas = ui.canvas()?;
    assert!(
        native::<Grid>(&canvas).Background().is_ok(),
        "土台の Grid に当たり判定のための背景があること"
    );
    let calls = Rc::new(Cell::new(0));
    canvas.on_draw({
        let calls = calls.clone();
        move |painter| {
            calls.set(calls.get() + 1);
            painter.fill_rect(Rect::new(10.0, 10.0, 40.0, 20.0), Color::rgb(0xff, 0, 0));
            painter.set_opacity(0.5);
            painter.fill_rect(Rect::new(60.0, 10.0, 20.0, 20.0), Color::rgb(0, 0, 0xff));
            painter.set_opacity(1.0);
            // 長方形でない塗り (ジオメトリを作る側) も描けること。
            painter.fill_polygon(
                &[
                    Point::new(100.0, 10.0),
                    Point::new(110.0, 30.0),
                    Point::new(90.0, 30.0),
                ],
                Color::rgb(0, 0x80, 0),
            );
            painter.set_dash(&[4.0, 4.0]);
            painter.line(
                Point::new(0.0, 40.5),
                Point::new(120.0, 40.5),
                Color::BLACK,
                1.0,
            );
            painter.set_dash(&[]);
            painter.set_text_align(Align::Center);
            painter.text("naui <&>", Point::new(60.0, 50.0), 14.0, Color::BLACK);
            // `{` で始まる文字も文字のまま描けること (XAML で描いていたころは
            // マークアップ拡張と読まれて面ごと壊れた)。
            painter.text("{Binding}", Point::new(60.0, 64.0), 10.0, Color::BLACK);
        }
    });

    let Some(pixels) = canvas.pixels_for_test(120.0, 80.0, 1.0) else {
        println!("     (Direct2D を使えない環境なので、確かめずに通す)");
        return Ok(());
    };
    assert_eq!(calls.get(), 1, "面の大きさで on_draw が呼ばれること");
    assert_eq!((pixels.0, pixels.1), (120, 80), "面の大きさの画素");
    assert_eq!(pixel(&pixels, 30, 20), (0, 0, 0xff, 0xff), "不透明の赤");
    assert_eq!(
        pixel(&pixels, 5, 5),
        (0, 0, 0, 0),
        "描いていないところは透明"
    );
    let (blue, _, _, alpha) = pixel(&pixels, 70, 20);
    assert!(
        (126..=129).contains(&alpha) && blue == alpha,
        "半透明の青は乗算済みで半分: {:?}",
        pixel(&pixels, 70, 20)
    );
    assert_eq!(pixel(&pixels, 100, 25).1, 0x80, "三角形の中は緑");
    assert_eq!(pixel(&pixels, 2, 40).3, 0xff, "破線の線のところ");
    assert_eq!(pixel(&pixels, 6, 40).3, 0, "破線の隙間");
    let (left, right) = inked_columns(&pixels, 50, 64).expect("文字が描かれること");
    let center = f64::from(left + right) / 2.0;
    assert!(
        (center - 60.0).abs() <= 2.0 && right - left > 20,
        "中央揃えの文字は点を中心に置かれる: {left}..{right}"
    );
    assert!(
        inked_columns(&pixels, 64, 80).is_some(),
        "`{{` で始まる文字も描かれること"
    );

    let doubled = canvas
        .pixels_for_test(120.0, 80.0, 2.0)
        .expect("倍率 2 でも描けること");
    assert_eq!(
        (doubled.0, doubled.1),
        (240, 160),
        "倍率の分だけ画素が増える"
    );
    assert_eq!(
        pixel(&doubled, 60, 40),
        (0, 0, 0xff, 0xff),
        "座標も倍率で伸びる"
    );
    assert_eq!(pixel(&doubled, 15, 15), (0, 0, 0, 0));

    // 機器が持てる大きさ (ここでは 16384 画素) を超える面は、倍率を下げて
    // 全体を描く。右端の印まで描けていること。
    let wide = ui.canvas()?;
    wide.on_draw(|painter| {
        let right = painter.width();
        painter.fill_rect(
            Rect::new(right - 1000.0, 0.0, 1000.0, 10.0),
            Color::rgb(0xff, 0, 0),
        );
    });
    let wide = wide
        .pixels_for_test(20000.0, 10.0, 1.0)
        .expect("大きすぎる面も描けること");
    assert!(wide.0 <= 16384, "面は機器の上限に収める: {} 画素", wide.0);
    assert_eq!(
        pixel(&wide, wide.0 - 10, 5),
        (0, 0, 0xff, 0xff),
        "倍率を下げて右端まで描くこと"
    );
    Ok(())
}

/// `Painter::text`'s `at.y` is the top of the em box, as on the other platforms:
/// the baseline of an "H" 40 high drawn from y = 10 comes about 0.8 × 40 lower.
/// DirectWrite lays a line out from the top of Segoe UI's whole ascent (1.08 × the
/// size), and drawing from there put the baseline 43 below.
fn canvas_text_top_is_the_em_box(ui: &Ui) -> Result<()> {
    let canvas = ui.canvas()?;
    canvas.on_draw(|painter| {
        painter.text("H", Point::new(10.0, 10.0), 40.0, Color::BLACK);
    });
    let Some(pixels) = canvas.pixels_for_test(120.0, 80.0, 1.0) else {
        println!("     (Direct2D を使えない環境なので、確かめずに通す)");
        return Ok(());
    };
    let inked: Vec<u32> = (0..pixels.1)
        .filter(|&y| (0..pixels.0).any(|x| pixel(&pixels, x, y).3 > 128))
        .collect();
    let (top, bottom) = (inked[0], inked[inked.len() - 1]);
    assert_em_box_baseline(top, bottom + 1);
    Ok(())
}

/// Checks the rows an "H" 40 high drawn from y = 10 was inked over: the baseline
/// (the row below the bottom of the H) is 0.72 to 0.88 × 40 below 10, and the top
/// of the H is inside the em box.
fn assert_em_box_baseline(top: u32, baseline: u32) {
    let depth = f64::from(baseline) - 10.0;
    assert!(
        (28.8..=35.2).contains(&depth),
        "baseline は em box の上端から大きさの 0.8 倍ほど下: 上端から {depth} (H は {top}..{baseline})"
    );
    assert!(top >= 9, "H の上は em box の中: {top}");
}

/// 4 x 4 RGBA pixels: the top two rows red, the bottom two blue.
fn two_bands() -> Vec<u8> {
    (0..16)
        .flat_map(|i| {
            if i < 8 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        })
        .collect()
}

/// Clipping, rotation, gradients, images and text measurement. Direct2D keeps no
/// stack of states, so naui keeps the transforms and pushes clips itself: a
/// rectangle along the axes becomes an axis-aligned clip, anything else (a circle,
/// a turned rectangle) a layer with a geometric mask. Files are decoded by WIC.
fn canvas_draws_the_broader_vocabulary(ui: &Ui) -> Result<()> {
    let red = Color::rgb(0xff, 0x00, 0x00);
    let blue = Color::rgb(0x00, 0x00, 0xff);
    let rgba = two_bands();
    let pixels = Bitmap::from_pixels(4, 4, &rgba)?;
    let png = Bitmap::from_bytes(&naui_core::media::encode_png(4, 4, &rgba)?)?;
    let widths = Rc::new(Cell::new((0.0, 0.0)));
    let canvas = ui.canvas()?;
    canvas.on_draw({
        let widths = widths.clone();
        move |painter| {
            widths.set((
                painter.text_width("WWWW", 12.0),
                painter.text_width("iiii", 12.0),
            ));
            painter.fill_rect(painter.bounds(), Color::WHITE);
            // 左上: 左半分だけを残して切り抜く。
            painter.save();
            painter.clip_rect(Rect::new(0.0, 0.0, 20.0, 40.0));
            painter.fill_rect(Rect::new(0.0, 0.0, 40.0, 40.0), red);
            painter.restore();
            // 上の中: 右へ伸びる棒を 90° 回すと下へ伸びる。
            painter.save();
            painter.translate(60.0, 10.0);
            painter.rotate(std::f64::consts::FRAC_PI_2);
            painter.fill_rect(Rect::new(0.0, -3.0, 25.0, 6.0), blue);
            painter.restore();
            // 上の 3 つ目: 左から右へ赤から青。
            painter.fill_rect(
                Rect::new(80.0, 0.0, 40.0, 40.0),
                Gradient::linear(Point::new(80.0, 0.0), Point::new(120.0, 0.0))
                    .stop(0.0, red)
                    .stop(1.0, blue),
            );
            // 右上: 動かした先で円に切り抜く (レイヤーの型も変換に従う)。
            painter.save();
            painter.translate(140.0, 20.0);
            painter.clip(&naui_core::Path::new().circle(Point::new(0.0, 0.0), 10.0));
            painter.fill_rect(Rect::new(-20.0, -20.0, 40.0, 40.0), red);
            painter.restore();
            // 左下: 上の 2 行だけを引き伸ばす。中下: PNG の全体を引き伸ばす。
            painter.draw_image_region(
                &pixels,
                Rect::new(0.0, 0.0, 4.0, 2.0),
                Rect::new(0.0, 40.0, 40.0, 40.0),
            );
            painter.draw_image(&png, Rect::new(40.0, 40.0, 40.0, 40.0));
            // 下の 3 つ目: 中心の赤から半径 15 の青へ。外側は青のまま続く。
            painter.fill_rect(
                Rect::new(80.0, 40.0, 40.0, 40.0),
                Gradient::radial(Point::new(100.0, 60.0), 15.0)
                    .stop(0.0, red)
                    .stop(1.0, blue),
            );
            // 右下: 45° 回した正方形で切り抜くと菱形になる (外接矩形ではない)。
            painter.save();
            painter.translate(140.0, 60.0);
            painter.rotate(std::f64::consts::FRAC_PI_4);
            painter.clip_rect(Rect::new(-5.0, -5.0, 10.0, 10.0));
            painter.fill_rect(Rect::new(-20.0, -20.0, 40.0, 40.0), blue);
            painter.restore();
            // 閉じ忘れた save と、その中の切り抜きは EndDraw を壊さない。
            painter.save();
            painter.clip(&naui_core::Path::new().circle(Point::new(0.0, 0.0), 1.0));
        }
    });

    let Some(drawn) = canvas.pixels_for_test(160.0, 80.0, 1.0) else {
        println!("     (Direct2D を使えない環境なので、確かめずに通す)");
        return Ok(());
    };
    let read = |x: u32, y: u32| {
        let (b, g, r, _) = pixel(&drawn, x, y);
        Color::rgb(r, g, b)
    };
    let is_red = |c: Color| c.r > 200 && c.g < 60 && c.b < 60;
    let is_blue = |c: Color| c.b > 200 && c.r < 60 && c.g < 60;
    let is_white = |c: Color| c.r > 240 && c.g > 240 && c.b > 240;
    let check = |name: &str, x: u32, y: u32, ok: &dyn Fn(Color) -> bool| {
        let c = read(x, y);
        assert!(ok(c), "{name} ({x}, {y}): {c}");
    };
    check("切り抜きの中", 10, 20, &is_red);
    check("切り抜きの外", 30, 20, &is_white);
    check("回した棒", 60, 30, &is_blue);
    check("回す前の向きには無い", 75, 10, &is_white);
    check("グラデーションの始め", 81, 20, &is_red);
    check("グラデーションの終わり", 118, 20, &is_blue);
    let middle = read(100, 20);
    assert!(
        middle.r > 60 && middle.b > 60,
        "グラデーションの中ほどは混ざる: {middle}"
    );
    check("動かした円の中", 140, 20, &is_red);
    check("円の外 (四角の隅)", 123, 3, &is_white);
    check("画像の一部 (上の 2 行)", 20, 70, &is_red);
    check("PNG の上半分", 60, 50, &is_red);
    check("PNG の下半分", 60, 70, &is_blue);
    check("放射の中心", 100, 60, &is_red);
    check("放射の外", 118, 78, &is_blue);
    check("菱形の中", 140, 55, &is_blue);
    check("菱形の外 (外接矩形の隅)", 135, 55, &is_white);

    let (wide, narrow) = widths.get();
    assert!(
        wide > narrow * 1.5 && narrow > 0.0,
        "文字幅は DirectWrite で測る (WWWW {wide}, iiii {narrow})"
    );
    Ok(())
}

/// An image wider than a Direct2D bitmap can be (16384 pixels on Direct3D 11) is
/// left out alone, as on the other platforms; the commands after it still draw.
fn canvas_skips_an_image_too_large_for_the_device(ui: &Ui) -> Result<()> {
    let plain = ui.canvas()?;
    plain.on_draw(|painter| painter.fill_rect(painter.bounds(), Color::WHITE));
    if plain.pixels_for_test(40.0, 40.0, 1.0).is_none() {
        println!("     (Direct2D を使えない環境なので、確かめずに通す)");
        return Ok(());
    }
    let wide = Bitmap::from_pixels(40_000, 1, &[0x80; 40_000 * 4])?;
    let canvas = ui.canvas()?;
    canvas.on_draw(move |painter| {
        painter.draw_image(&wide, Rect::new(0.0, 0.0, 40.0, 10.0));
        painter.fill_rect(Rect::new(0.0, 20.0, 40.0, 20.0), Color::rgb(0xff, 0, 0));
    });
    // 描くのに失敗すると `None` になる (Direct2D は使えると確かめてある)。
    let pixels = canvas
        .pixels_for_test(40.0, 40.0, 1.0)
        .expect("作れない画像で描画全体が失敗しない");
    assert_eq!(
        pixel(&pixels, 20, 30),
        (0, 0, 0xff, 0xff),
        "作れない画像の後ろの命令も描かれる"
    );
    Ok(())
}

/// Shown on screen, the surface is a `SpriteVisual` placed over the `Grid` whose
/// brush shows a drawing surface covering the surface in physical pixels.
fn canvas_draws_onto_a_composition_surface(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Composition::{
        CompositionDrawingSurface, CompositionSurfaceBrush, SpriteVisual,
    };
    use naui_winui3::Microsoft::UI::Xaml::Hosting::ElementCompositionPreview;

    let window = ui.window("描画面", 200.0, 150.0)?;
    let canvas = ui.canvas()?;
    canvas.set_sizing(Sizing::fixed(120.0, 80.0));
    let calls = Rc::new(Cell::new(0));
    canvas.on_draw({
        let calls = calls.clone();
        move |painter| {
            calls.set(calls.get() + 1);
            painter.fill_rect(painter.bounds(), Color::rgb(0, 0x80, 0xff));
        }
    });
    window.set_child(&canvas);
    window.show();
    let element = native::<UIElement>(&canvas);
    let visual = || {
        ElementCompositionPreview::GetElementChildVisual(&element)
            .ok()
            .and_then(|visual| visual.cast::<SpriteVisual>().ok())
    };
    pump_until(CANVAS_TIMEOUT, || calls.get() > 0 && visual().is_some());
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if canvas.size().0 <= 0.0 {
            println!("     (面に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let visual = visual().expect("面の上に SpriteVisual が置かれること");
        let scale = element
            .XamlRoot()
            .and_then(|root| root.RasterizationScale())
            .expect("倍率");
        let surface: CompositionDrawingSurface = visual
            .Brush()
            .and_then(|brush| brush.cast::<CompositionSurfaceBrush>())
            .and_then(|brush| brush.Surface())
            .and_then(|surface| surface.cast())
            .expect("ブラシが描画用の面を映すこと");
        let pixels = surface.SizeInt32().expect("面の画素数");
        assert_eq!(
            (pixels.Width, pixels.Height),
            ((120.0 * scale).ceil() as i32, (80.0 * scale).ceil() as i32),
            "面は物理画素で作る (倍率 {scale})"
        );
        let size = visual.Size().expect("見た目の大きさ");
        assert!(
            (f64::from(size.X) - f64::from(pixels.Width) / scale).abs() < 0.01
                && (f64::from(size.Y) - f64::from(pixels.Height) / scale).abs() < 0.01,
            "見た目は面の 1 画素が画面の 1 画素になる大きさ: {size:?}"
        );

        // GPU のリセットを Direct3D の知らせで真似る。アプリが描き直しを頼まなくても、
        // デバイスを作り直して面を描き直すこと (動かないグラフが消えたままにならない)。
        let before = calls.get();
        if !canvas.signal_device_removed_for_test() {
            println!("     (デバイスの除去を知らせられない環境なので、復旧は確かめない)");
            return;
        }
        pump_until(CANVAS_TIMEOUT, || calls.get() > before);
        assert!(
            calls.get() > before,
            "デバイスの除去が知らされたら、頼まれなくても描き直すこと"
        );
        let after = surface.SizeInt32().expect("復旧後の面の画素数");
        assert_eq!(
            (after.Width, after.Height),
            (pixels.Width, pixels.Height),
            "復旧後も同じ面に描くこと"
        );
        assert!(
            !canvas.signal_device_removed_for_test() || {
                // 作り直したデバイスにも知らせが付いていること。二度目も描き直す。
                let second = calls.get();
                pump_until(CANVAS_TIMEOUT, || calls.get() > second);
                calls.get() > second
            },
            "作り直したデバイスの除去でも描き直すこと"
        );
    }));
    window.close();
    match outcome {
        Ok(()) => Ok(()),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// Color roles are read from the theme brushes for the surface's own theme, and
/// switching the window's theme draws the surface again without `redraw`. The left
/// half is filled with the text color's role and the right half with a fixed red;
/// pixels come from the same replay drawn offscreen.
fn canvas_follows_light_and_dark(ui: &Ui) -> Result<()> {
    let window = ui.window("描画面の明暗", 200.0, 150.0)?;
    window.set_theme(Theme::Light)?;
    let canvas = ui.canvas()?;
    canvas.set_sizing(Sizing::fixed(60.0, 40.0));
    type Seen = (bool, (Color, f64), (Color, f64), (Color, f64));
    let seen: Rc<RefCell<Vec<Seen>>> = Rc::new(RefCell::new(Vec::new()));
    canvas.on_draw({
        let seen = seen.clone();
        move |painter| {
            seen.borrow_mut().push((
                painter.is_dark(),
                painter.role_color(TextColor::Default),
                painter.role_color(TextColor::Secondary),
                painter.role_color(TextColor::Danger),
            ));
            painter.fill_rect(Rect::new(0.0, 0.0, 30.0, 40.0), TextColor::Default);
            painter.fill_rect(Rect::new(30.0, 0.0, 30.0, 40.0), Color::rgb(0xff, 0, 0));
        }
    });
    window.set_child(&canvas);
    window.show();
    let element = native::<FrameworkElement>(&canvas);
    let theme_is = |theme: ElementTheme| element.ActualTheme().is_ok_and(|t| t == theme);
    // 表示して最初に描くまで待ち、最初の表示で積まれた描き直し (大きさや倍率の
    // 変化) も済ませてから切り替える。そうしないと、切り替えのあとに走った最初の
    // 描画を、テーマが変わったための描き直しと取り違える。
    pump_until(CANVAS_TIMEOUT, || {
        theme_is(ElementTheme::Light) && !seen.borrow().is_empty()
    });
    pump_until(Duration::from_millis(500), || false);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let brightness = |c: Color| u32::from(c.r) + u32::from(c.g) + u32::from(c.b);
        // 危険の色はどの環境でも赤系 (アクセントは灰色にもなるので見ない)。
        let reddish = |c: Color| c.r > c.g.saturating_add(40) && c.r > c.b.saturating_add(40);
        // 乗算済みの BGRA。
        let sum = |(b, g, r, _): (u8, u8, u8, u8)| u32::from(r) + u32::from(g) + u32::from(b);
        let Some(pixels) = canvas.pixels_for_test(60.0, 40.0, 1.0) else {
            println!("     (Direct2D を使えない環境なので、確かめずに通す)");
            return;
        };
        let light = *seen.borrow().last().expect("描くときに呼ばれること");
        assert!(
            reddish(light.3 .0),
            "明るい外観の危険の色は赤寄り: {light:?}"
        );
        assert!(!light.0, "明るいテーマでは is_dark が偽");
        assert!(
            brightness(light.1 .0) < 150,
            "明るいテーマの文字色は暗い: {light:?}"
        );
        assert!(
            light.2 .1 < light.1 .1,
            "副次の文字色は本文より薄い (アルファが落ちていない): {light:?}"
        );
        let left = pixel(&pixels, 15, 20);
        assert!(
            sum(left) < 150 && left.3 > 128,
            "明るいテーマでは役割の色が暗く塗られる: {left:?}"
        );

        let drawn = seen.borrow().len();
        window.set_theme(Theme::Dark).expect("テーマ");
        pump_until(CANVAS_TIMEOUT, || {
            theme_is(ElementTheme::Dark) && seen.borrow().len() > drawn
        });
        assert!(
            theme_is(ElementTheme::Dark),
            "面の ActualTheme が暗くなること"
        );
        if canvas.size().0 > 0.0 {
            assert!(
                seen.borrow().len() > drawn,
                "テーマが変わると頼まれなくても描き直すこと"
            );
        } else {
            println!("     (面に実寸が付かない環境なので、描き直しは確かめない)");
        }
        let pixels = canvas.pixels_for_test(60.0, 40.0, 1.0).expect("画素");
        let dark = *seen.borrow().last().unwrap();
        assert!(reddish(dark.3 .0), "暗い外観の危険の色は赤寄り: {dark:?}");
        assert!(dark.0, "暗いテーマでは is_dark が真");
        assert!(
            brightness(dark.1 .0) > 600,
            "暗いテーマの文字色は明るい: {dark:?}"
        );
        assert!(
            dark.2 .1 < dark.1 .1,
            "暗いテーマでも副次の文字色は薄い: {dark:?}"
        );
        let left = pixel(&pixels, 15, 20);
        assert!(
            sum(left) > 600,
            "暗いテーマでは役割の色が明るく塗られる: {left:?}"
        );
        assert_eq!(
            pixel(&pixels, 45, 20),
            (0, 0, 0xff, 0xff),
            "固定の色はテーマで変わらない"
        );
    }));
    window.close();
    match outcome {
        Ok(()) => Ok(()),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// Moved to another window, a surface watches the new window's `XamlRoot.Changed`
/// and no longer the old one's.
///
/// Both `SizeChanged` (which has so far always come with the move) and `Loaded`
/// lead there, so this does not tell the two apart. Redrawing at a different scale
/// needs two displays with different scales and is not checked.
fn canvas_follows_the_window_it_moves_to(ui: &Ui) -> Result<()> {
    let first = ui.window("描画面の移動元", 200.0, 150.0)?;
    let second = ui.window("描画面の移動先", 200.0, 150.0)?;
    first.show();
    second.show();
    let baseline = naui_windows::Canvas::root_watches_for_test();
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        let canvas = ui.canvas()?;
        canvas.set_sizing(Sizing::fixed(80.0, 60.0));
        let drawn = Rc::new(Cell::new(false));
        canvas.on_draw({
            let drawn = drawn.clone();
            move |painter| {
                drawn.set(true);
                painter.fill_rect(painter.bounds(), Color::BLACK);
            }
        });
        first.set_child(&canvas);
        pump_until(CANVAS_TIMEOUT, || drawn.get());
        if !drawn.get() {
            println!("     (面に実寸が付かない環境なので、確かめずに通す)");
            return Ok(());
        }
        assert!(
            canvas.watches_current_root_for_test(),
            "移す前の窓を見ている"
        );

        first.set_child(&ui.label("空")?);
        second.set_child(&canvas);
        pump_until(CANVAS_TIMEOUT, || canvas.watches_current_root_for_test());
        assert!(
            canvas.watches_current_root_for_test(),
            "移った先の窓の XamlRoot.Changed を購読し直すこと"
        );
        assert_eq!(
            naui_windows::Canvas::root_watches_for_test(),
            baseline + 1,
            "移す前の窓の購読は外すこと"
        );
        Ok(())
    }));
    first.close();
    second.close();
    match outcome {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// A surface watches its window's `XamlRoot.Changed` to notice scale changes. The
/// `XamlRoot` outlives it, so dropping the surface must unsubscribe; otherwise
/// remaking surfaces in one window piles up delegates.
fn canvas_unsubscribes_from_the_root_when_dropped(ui: &Ui) -> Result<()> {
    let window = ui.window("描画面の作り直し", 200.0, 150.0)?;
    window.show();
    let baseline = naui_windows::Canvas::root_watches_for_test();
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        for round in 0..3 {
            let canvas = ui.canvas()?;
            canvas.set_sizing(Sizing::fixed(80.0, 60.0));
            let drawn = Rc::new(Cell::new(false));
            canvas.on_draw({
                let drawn = drawn.clone();
                move |painter| {
                    drawn.set(true);
                    painter.fill_rect(painter.bounds(), Color::BLACK);
                }
            });
            window.set_child(&canvas);
            pump_until(CANVAS_TIMEOUT, || drawn.get());
            if !drawn.get() {
                println!("     (面に実寸が付かない環境なので、確かめずに通す)");
                return Ok(());
            }
            assert_eq!(
                naui_windows::Canvas::root_watches_for_test(),
                baseline + 1,
                "{round} 回目: 描いた面は XamlRoot.Changed を 1 つだけ購読する"
            );
            window.set_child(&ui.label("空")?);
            drop(canvas);
            assert_eq!(
                naui_windows::Canvas::root_watches_for_test(),
                baseline,
                "{round} 回目: 捨てた面は購読を外す"
            );
        }
        Ok(())
    }));
    window.close();
    match outcome {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// The maximum time to wait for a shown surface to be drawn.
const CANVAS_TIMEOUT: Duration = Duration::from_secs(3);

fn toggle_switches_and_notifies(ui: &Ui) -> Result<()> {
    let switch = ui.toggle("通知")?;
    assert!(!switch.is_on(), "はじめは切れていること");

    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    switch.on_toggle(move |on| sink.borrow_mut().push(on));

    toggle(&switch);
    assert!(switch.is_on(), "入ること");
    assert!(
        native::<ToggleSwitch>(&switch).IsOn().unwrap_or(false),
        "ネイティブの ToggleSwitch も入っていること"
    );
    assert_eq!(
        seen.borrow().as_slice(),
        [true].as_slice(),
        "入ったことが届くこと"
    );

    // プログラムからの `set_on` は通知しない (4 環境で同じ約束)。
    switch.set_on(false);
    assert!(!switch.is_on(), "切れること");
    assert_eq!(
        seen.borrow().len(),
        1,
        "set_on では on_toggle を呼ばないこと"
    );
    Ok(())
}

fn text_round_trip(ui: &Ui) -> Result<()> {
    let input = ui.text_input("はじめ")?;
    assert_eq!(input.text(), "はじめ");

    // 打鍵は UI オートメーションの Value パターンでは起こせない。TextBox の
    // peer が Value を返すのは既定テンプレートが当たってからで、画面に出て
    // いないコントロールにはまだ当たっていない (`GetPattern` が空を返す)。
    // キーを打ったとき WinUI 自身が行うのと同じ、`TextBox.Text` の書き換えで
    // 代える。ここから先は利用者が打ったときと同じ経路を通る。
    native::<TextBox>(&input)
        .SetText(&HSTRING::from("こんにちは naui"))
        .expect("TextBox への書き込み");
    assert_eq!(input.text(), "こんにちは naui", "打った文字が読めること");

    input.set_text("差し替え");
    assert_eq!(
        native::<TextBox>(&input)
            .Text()
            .expect("TextBox の文字列")
            .to_string(),
        "差し替え",
        "ネイティブの TextBox にも届くこと"
    );

    // 表示中と同じ文字列は書き直さないので、カーソルの位置も変わらない。
    let text_box = native::<TextBox>(&input);
    text_box.SetSelectionStart(2).expect("カーソルの位置");
    input.set_text("差し替え");
    assert_eq!(
        text_box.SelectionStart().expect("カーソルの位置"),
        2,
        "同じ文字列の set_text はカーソルを動かさないこと"
    );
    Ok(())
}

fn label_round_trips(ui: &Ui) -> Result<()> {
    let label = ui.label("見出し")?;
    assert_eq!(label.text(), "見出し");
    label.set_text("差し替え");
    assert_eq!(label.text(), "差し替え");
    assert_eq!(
        native::<TextBlock>(&label)
            .Text()
            .expect("TextBlock の文字列")
            .to_string(),
        "差し替え",
        "ネイティブの TextBlock にも届くこと"
    );
    Ok(())
}

/// `set_role` gives `Primary` the theme's `AccentButtonStyle`. WinUI has no style for
/// destructive actions, so `Destructive` clears the `Style` the same as `Normal`.
fn button_role_maps_to_accent_style(ui: &Ui) -> Result<()> {
    let button = ui.button("保存")?;
    let native = native::<XamlButton>(&button);
    let accent = Application::Current()
        .and_then(|app| app.Resources())
        .and_then(|resources| {
            resources.Lookup(&PropertyValue::CreateString(&HSTRING::from(
                "AccentButtonStyle",
            ))?)
        })
        .and_then(|value| value.cast::<Style>())
        .expect("テーマに AccentButtonStyle があること");
    // `Style` が空なら既定のボタンの見た目になる。
    let style = || native.Style().ok();
    assert_eq!(style(), None, "作った直後は Style が空であること");

    button.set_role(ButtonRole::Primary);
    assert_eq!(
        style(),
        Some(accent.clone()),
        "主ボタンは AccentButtonStyle"
    );
    button.set_role(ButtonRole::Destructive);
    assert_eq!(style(), None, "破壊的な操作は既定の見た目に戻ること");
    button.set_role(ButtonRole::Primary);
    button.set_role(ButtonRole::Normal);
    assert_eq!(style(), None, "既定へ戻すと Style が空になること");
    Ok(())
}

/// `set_style` / `set_color` map to WinUI's type ramp and theme resources.
///
/// naui holds neither point sizes nor colors, so what is checked is "whether the
/// values Fluent decides come in" and "whether both take effect when a level and a
/// role are layered".
fn label_style_and_color_map_to_the_type_ramp(ui: &Ui) -> Result<()> {
    let label = ui.label("見出し")?;
    let native = native::<TextBlock>(&label);
    let font_size = || native.FontSize().expect("FontSize");

    // 段階が上がるほど級数も上がる。値を決めるのは type ramp のほう。
    let mut sizes: Vec<(TextStyle, f64)> = Vec::new();
    for style in [
        TextStyle::Caption,
        TextStyle::Body,
        TextStyle::Subtitle,
        TextStyle::Title,
        TextStyle::LargeTitle,
    ] {
        label.set_style(style);
        sizes.push((style, font_size()));
    }
    for pair in sizes.windows(2) {
        assert!(
            pair[1].1 > pair[0].1,
            "段階が上がるほど大きくなること: {:?} {} / {:?} {}",
            pair[0].0,
            pair[0].1,
            pair[1].0,
            pair[1].1
        );
    }

    // `Heading` は本文と同じ級数で、太さだけが違う。
    label.set_style(TextStyle::Body);
    let body_size = font_size();
    let body_weight = native.FontWeight().expect("FontWeight").Weight;
    label.set_style(TextStyle::Heading);
    assert!(
        (font_size() - body_size).abs() < 0.5,
        "見出しは本文と同じ級数であること: {body_size} / {}",
        font_size()
    );
    assert!(
        native.FontWeight().expect("FontWeight").Weight > body_weight,
        "見出しは本文より太いこと"
    );

    // 色は役割ごとに違うブラシへ落ちる。段階の上へ重ねるので、
    // 色を変えても級数はそのまま残る (`Style` の `BasedOn`)。
    label.set_style(TextStyle::Title);
    let title_size = font_size();
    let mut seen = Vec::new();
    for color in TextColor::ALL {
        label.set_color(color);
        assert!(
            (font_size() - title_size).abs() < 0.5,
            "{color:?} にしても段階が残ること: {title_size} / {}",
            font_size()
        );
        let brush = native
            .Foreground()
            .expect("Foreground")
            .cast::<SolidColorBrush>()
            .expect("テーマリソースは SolidColorBrush であること");
        let current = brush.Color().expect("ブラシの色");
        assert!(
            !seen.contains(&current),
            "{color:?} が別の役割と同じ色になっている: {current:?}"
        );
        seen.push(current);
    }
    Ok(())
}

/// `set_color` of the headings and labels puts the theme's color on the text, keeps its
/// font, stays when the text is written again, and is taken off while disabled so that
/// the control's own disabled color shows.
fn text_colors_reach_headings_and_labels(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::{
        CheckBox, Expander as XamlExpander, ToggleSwitch,
    };

    let expander = ui.expander("Details")?;
    let group = ui.group("Group")?;
    let checkbox = ui.checkbox("Check")?;
    let toggle = ui.toggle("Switch")?;
    let radio = ui.radio_group()?;
    radio.set_items(&["One", "Two"]);
    let label = ui.label("Label")?;
    label.set_color(TextColor::Danger);

    let color = |text: &TextBlock| {
        text.Foreground()
            .expect("Foreground")
            .cast::<SolidColorBrush>()
            .expect("SolidColorBrush")
            .Color()
            .expect("ブラシの色")
    };
    let danger = color(&native::<TextBlock>(&label));
    let texts = || {
        let switch = native::<ToggleSwitch>(&toggle);
        let mut contents = vec![
            native::<XamlExpander>(&expander).Header().expect("Header"),
            native::<CheckBox>(&checkbox).Content().expect("Content"),
            switch.OnContent().expect("OnContent"),
            switch.OffContent().expect("OffContent"),
        ];
        contents.extend(
            radio
                .native_buttons()
                .iter()
                .map(|button| button.Content().expect("Content")),
        );
        contents
            .iter()
            .map(|content| content.cast::<TextBlock>().expect("TextBlock"))
            .collect::<Vec<_>>()
    };
    let set_color = |color| {
        expander.set_color(color);
        group.set_color(color);
        checkbox.set_color(color);
        toggle.set_color(color);
        radio.set_color(color);
    };
    let set_enabled = |enabled| {
        expander.set_enabled(enabled);
        checkbox.set_enabled(enabled);
        toggle.set_enabled(enabled);
        radio.set_enabled(enabled);
    };
    let all_danger = || texts().iter().all(|text| color(text) == danger);
    let no_style = || texts().iter().all(|text| text.Style().is_err());

    let sizes = || {
        texts()
            .iter()
            .map(|text| text.FontSize().expect("FontSize"))
            .collect::<Vec<_>>()
    };
    let before = sizes();
    let heading_size = group.native_heading().FontSize().expect("FontSize");
    assert!(no_style(), "既定では Style を付けないこと");

    set_color(TextColor::Danger);
    assert!(all_danger(), "Label と同じ色になること");
    assert_eq!(sizes(), before, "文字の大きさは変わらないこと");
    assert_eq!(color(&group.native_heading()), danger);
    assert_eq!(
        group.native_heading().FontSize().expect("FontSize"),
        heading_size
    );

    expander.set_text("Other");
    radio.set_items(&["Three"]);
    assert!(all_danger(), "書き直しても残ること");

    set_enabled(false);
    assert!(no_style(), "無効の間は部品の無効の色に任せること");
    set_color(TextColor::Danger);
    assert!(no_style(), "無効の間に指定しても同じこと");
    set_enabled(true);
    assert!(all_danger(), "有効へ戻すと色も戻ること");

    // 部品そのものは有効のまま、外側の Expander だけを無効にする。
    let outer = ui.expander("Outer")?;
    let inside = ui.stack(Orientation::Vertical)?;
    inside.append(&expander);
    inside.append(&checkbox);
    inside.append(&toggle);
    inside.append(&radio);
    outer.set_child(&inside);
    outer.set_expanded(true);
    let window = ui.window("text colors", 400.0, 400.0)?;
    window.set_child(&outer);
    window.show();
    pump_until(POPOVER_TIMEOUT, || {
        native::<CheckBox>(&checkbox).IsLoaded().unwrap_or(false)
    });
    assert!(all_danger(), "有効な入れ物の中では色が付くこと");
    outer.set_enabled(false);
    pump_until(POPOVER_TIMEOUT, no_style);
    assert!(no_style(), "入れ物が無効の間も無効の色に任せること");
    radio.set_items(&["Four"]);
    set_enabled(true);
    set_color(TextColor::Danger);
    pump_until(POPOVER_TIMEOUT, no_style);
    assert!(no_style(), "入れ物が無効の間に指定しても同じこと");
    outer.set_enabled(true);
    pump_until(POPOVER_TIMEOUT, all_danger);
    assert!(all_danger(), "入れ物を有効へ戻すと色も戻ること");
    window.close();

    set_color(TextColor::Default);
    assert!(no_style(), "既定へ戻ること");
    assert_ne!(color(&group.native_heading()), danger);
    Ok(())
}

/// The text of a row that cannot be selected is drawn in the disabled text color, and
/// the text of a row that can is not.
fn label_disabled_is_dimmed(ui: &Ui) -> Result<()> {
    use naui_core::ListItem;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{ListViewItem, Panel};

    let list = ui.list()?;
    list.set_items(&[
        ListItem::new("選べる").detail("補助"),
        ListItem::new("選べない").detail("補助").enabled(false),
    ]);
    let items = list.native_list_view().Items().expect("Items");
    // 行 → 中身の入れ物 → 縦の並び → 本文 (最初の TextBlock) の文字色。
    let title_color = |slot: u32| {
        let row = items
            .GetAt(slot)
            .expect("行")
            .cast::<ListViewItem>()
            .expect("ListViewItem");
        let holder = row
            .Content()
            .expect("中身")
            .cast::<Panel>()
            .expect("入れ物");
        let column = holder
            .Children()
            .expect("入れ物の子")
            .GetAt(0)
            .expect("縦の並び")
            .cast::<Panel>()
            .expect("縦の並びの Panel");
        let title = column
            .Children()
            .expect("縦の並びの子")
            .GetAt(0)
            .expect("本文")
            .cast::<TextBlock>()
            .expect("TextBlock");
        title
            .Foreground()
            .expect("Foreground")
            .cast::<SolidColorBrush>()
            .expect("テーマリソースは SolidColorBrush であること")
            .Color()
            .expect("ブラシの色")
    };
    let selectable = title_color(0);
    let unselectable = title_color(1);
    assert!(
        unselectable != selectable,
        "選べない行の本文が選べる行と同じ色のまま: {selectable:?}"
    );
    Ok(())
}

fn slider_clamp(ui: &Ui) -> Result<()> {
    let slider = ui.slider(0.0, 10.0)?;
    slider.set_value(5.0);
    assert!((slider.value() - 5.0).abs() < 0.001, "範囲内はそのまま");

    slider.set_value(99.0);
    assert!((slider.value() - 10.0).abs() < 0.001, "上限で止まること");
    slider.set_value(-99.0);
    assert!((slider.value() - 0.0).abs() < 0.001, "下限で止まること");

    let xaml = native::<XamlSlider>(&slider);
    assert!(
        (xaml.Minimum().unwrap_or(-1.0) - 0.0).abs() < 0.001
            && (xaml.Maximum().unwrap_or(-1.0) - 10.0).abs() < 0.001,
        "ネイティブの Slider にも範囲が入っていること"
    );
    Ok(())
}

fn progress_clamp(ui: &Ui) -> Result<()> {
    let progress = ui.progress_bar()?;
    // 進捗バーの中身は Grid + Border 2 つで、2 つ目が伸び縮みする前景。
    // `value()` は Rust 側の控えを返すだけなので、ネイティブの幅も見る。
    let fill = native::<Grid>(&progress)
        .Children()
        .and_then(|children| children.GetAt(1))
        .expect("前景の Border")
        .cast::<FrameworkElement>()
        .expect("Border は FrameworkElement");

    progress.set_value(1.0);
    let full = fill.Width().expect("前景の幅");
    assert!(full > 0.0, "いっぱいのときに幅があること");

    progress.set_value(0.5);
    assert!((progress.value() - 0.5).abs() < 0.001);
    assert!(
        (fill.Width().expect("前景の幅") - full / 2.0).abs() < 0.5,
        "半分なら前景も半分の幅になること"
    );

    progress.set_value(2.0);
    assert!((progress.value() - 1.0).abs() < 0.001, "上限で止まること");
    assert!(
        (fill.Width().expect("前景の幅") - full).abs() < 0.5,
        "上限を超えても前景は伸びないこと"
    );

    progress.set_value(-2.0);
    assert!((progress.value() - 0.0).abs() < 0.001, "下限で止まること");
    assert!(
        fill.Width().expect("前景の幅").abs() < 0.5,
        "下限では前景が消えること"
    );
    Ok(())
}

fn combo_box_selection_round_trips(ui: &Ui) -> Result<()> {
    let combo = ui.combo_box()?;
    combo.set_items(&["東京", "大阪", "札幌"]);
    assert_eq!(combo.len(), 3);
    assert_eq!(combo.selected(), None, "はじめは未選択であること");

    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    combo.on_select(move |index| sink.borrow_mut().push(index));

    combo.select(1);
    assert_eq!(combo.selected(), Some(1));
    assert_eq!(
        native::<XamlComboBox>(&combo).SelectedIndex().unwrap_or(-1),
        1,
        "ネイティブの ComboBox にも入っていること"
    );
    assert_eq!(
        seen.borrow().as_slice(),
        [1].as_slice(),
        "選んだことが届くこと"
    );

    // `set_selected` は通知しない。
    combo.set_selected(2);
    assert_eq!(combo.selected(), Some(2));
    assert_eq!(seen.borrow().len(), 1, "set_selected では通知しないこと");
    Ok(())
}

/// The days in a `CalendarView`'s `SelectedDates`, as (year, month, day) in the
/// Gregorian calendar.
fn calendar_selected_days(view: &CalendarView) -> Vec<(i32, i32, i32)> {
    let dates = view.SelectedDates().expect("SelectedDates");
    let calendar = windows::Globalization::Calendar::new().expect("Calendar");
    calendar
        .ChangeCalendarSystem(&windows::Globalization::CalendarIdentifiers::Gregorian().unwrap())
        .unwrap();
    (0..dates.Size().unwrap_or(0))
        .filter_map(|i| dates.GetAt(i).ok())
        .map(|date| {
            calendar.SetDateTime(date).unwrap();
            (
                calendar.Year().unwrap(),
                calendar.Month().unwrap(),
                calendar.Day().unwrap(),
            )
        })
        .collect()
}

fn calendar_value_round_trips(ui: &Ui) -> Result<()> {
    use naui_core::DateTime;
    let calendar = ui.calendar()?;
    let view = calendar.native_calendar_view();
    assert_eq!(
        view.SelectionMode().unwrap(),
        CalendarViewSelectionMode::Single,
        "1 日だけ選ばせること"
    );
    assert_eq!(
        view.CalendarIdentifier().unwrap().to_string(),
        "GregorianCalendar",
        "暦は西暦に固定すること"
    );
    // 週の始まりはユーザーのロケール (地域の設定) の LOCALE_IFIRSTDAYOFWEEK
    // (月曜日 = 0 … 日曜日 = 6) に従うこと。
    let mut first = [0u16; 2];
    let written = unsafe {
        windows::Win32::Globalization::GetLocaleInfoEx(
            windows_core::PCWSTR::null(),
            windows::Win32::Globalization::LOCALE_IFIRSTDAYOFWEEK
                | windows::Win32::Globalization::LOCALE_RETURN_NUMBER,
            Some(&mut first),
        )
    };
    assert_ne!(written, 0, "週の始まりを読めること");
    assert_eq!(
        view.FirstDayOfWeek().unwrap(),
        windows::Globalization::DayOfWeek((i32::from(first[0]) + 1) % 7),
        "週の始まりがユーザーの設定に従うこと"
    );
    assert!(calendar.value().is_valid(), "初期値は現在日時");
    assert_eq!(
        calendar_selected_days(&view).len(),
        1,
        "はじめから 1 日選ばれていること"
    );

    let seen = Rc::new(RefCell::new(Vec::new()));
    calendar.on_change({
        let seen = seen.clone();
        move |value| seen.borrow_mut().push(value)
    });
    calendar.set_value(DateTime::new(2026, 11, 31, 9, 30));
    assert_eq!(
        calendar.value(),
        DateTime::new(2026, 11, 30, 9, 30),
        "丸めること"
    );
    assert_eq!(calendar_selected_days(&view), vec![(2026, 11, 30)]);
    assert!(seen.borrow().is_empty(), "set_value は通知しないこと");

    calendar.pick(DateTime::new(2027, 1, 5, 18, 0));
    assert_eq!(
        calendar.value(),
        DateTime::new(2027, 1, 5, 9, 30),
        "時刻を保つこと"
    );
    assert_eq!(calendar_selected_days(&view), vec![(2027, 1, 5)]);
    calendar.pick(DateTime::date(2027, 1, 5));
    assert_eq!(
        seen.borrow().as_slice(),
        [DateTime::new(2027, 1, 5, 9, 30)].as_slice(),
        "選ばれている日なら通知しないこと"
    );

    calendar.set_enabled(false);
    calendar.pick(DateTime::date(2027, 1, 9));
    assert_eq!(calendar.value(), DateTime::new(2027, 1, 5, 9, 30));
    assert_eq!(seen.borrow().len(), 1, "無効なら何もしないこと");
    calendar.set_enabled(true);

    // ネイティブ側の選択の変化。コードからの変更で SelectedDatesChanged が
    // その場で出るときだけ確かめる (出ない環境では利用者の操作でしか届かない)。
    let fired = Arc::new(AtomicUsize::new(0));
    let token = view
        .SelectedDatesChanged(&windows::Foundation::TypedEventHandler::new({
            let fired = fired.clone();
            move |_, _| {
                fired.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }))
        .unwrap();
    view.SelectedDates().unwrap().Clear().unwrap();
    let _ = view.RemoveSelectedDatesChanged(token);
    if fired.load(Ordering::SeqCst) > 0 {
        // 選んでいた日を外すと、通知せずに選び直す。
        assert_eq!(
            calendar_selected_days(&view),
            vec![(2027, 1, 5)],
            "選び直すこと"
        );
        assert_eq!(seen.borrow().len(), 1);
    } else {
        eprintln!("SKIP: コードからの SelectedDates の変更では SelectedDatesChanged が出なかった");
        calendar.set_value(calendar.value());
    }
    Ok(())
}

fn calendar_stays_inside_the_range(ui: &Ui) -> Result<()> {
    use naui_core::DateTime;
    let calendar = ui.calendar()?;
    let view = calendar.native_calendar_view();
    let widest = (view.MinDate().unwrap(), view.MaxDate().unwrap());
    calendar.set_value(DateTime::new(2026, 6, 15, 9, 30));
    calendar.set_range(
        Some(DateTime::new(2026, 6, 10, 12, 0)),
        Some(DateTime::new(2026, 6, 20, 12, 0)),
    );
    assert_eq!(calendar.value(), DateTime::new(2026, 6, 15, 9, 30));
    let ranged = (view.MinDate().unwrap(), view.MaxDate().unwrap());
    assert!(
        ranged.0.UniversalTime > widest.0.UniversalTime
            && ranged.1.UniversalTime < widest.1.UniversalTime,
        "MinDate / MaxDate が狭まること: 範囲なし {} .. {}、範囲あり {} .. {}",
        widest.0.UniversalTime,
        widest.1.UniversalTime,
        ranged.0.UniversalTime,
        ranged.1.UniversalTime
    );
    assert!(
        ranged.1.UniversalTime - ranged.0.UniversalTime > 10 * 24 * 3_600 * 10_000_000,
        "端の日を丸ごと含むこと"
    );

    let seen = Rc::new(RefCell::new(Vec::new()));
    calendar.on_change({
        let seen = seen.clone();
        move |value| seen.borrow_mut().push(value)
    });
    calendar.pick(DateTime::date(2026, 6, 20));
    assert_eq!(calendar.value(), DateTime::new(2026, 6, 20, 9, 30));
    calendar.pick(DateTime::date(2026, 1, 1));
    assert_eq!(
        calendar.value(),
        DateTime::new(2026, 6, 10, 9, 30),
        "下限で止まること"
    );
    assert_eq!(calendar_selected_days(&view), vec![(2026, 6, 10)]);
    assert_eq!(seen.borrow().len(), 2);

    calendar.set_value(DateTime::date(2030, 1, 1));
    assert_eq!(
        calendar.value(),
        DateTime::date(2026, 6, 20),
        "通知せずに端へ寄ること"
    );
    assert_eq!(seen.borrow().len(), 2);

    // 範囲を外すと、既定の前後 100 年より広く戻ること。
    calendar.set_range(None, None);
    assert_eq!(
        (view.MinDate().unwrap(), view.MaxDate().unwrap()),
        widest,
        "範囲なしの広さへ戻ること"
    );
    calendar.pick(DateTime::date(1900, 1, 1));
    assert_eq!(calendar.value(), DateTime::date(1900, 1, 1));
    assert_eq!(calendar_selected_days(&view), vec![(1900, 1, 1)]);
    Ok(())
}

fn radio_group_selects_one(ui: &Ui) -> Result<()> {
    let radio = ui.radio_group()?;
    radio.set_items(&["小", "中", "大"]);
    assert_eq!(radio.len(), 3);

    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    radio.on_select(move |index| sink.borrow_mut().push(index));

    let buttons = radio.native_buttons();
    select(
        &buttons[1]
            .cast::<UIElement>()
            .expect("RadioButton の要素化"),
    );
    assert_eq!(radio.selected(), Some(1));
    assert_eq!(
        seen.borrow().as_slice(),
        [1].as_slice(),
        "選んだことが届くこと"
    );

    // 排他は WinUI が `GroupName` を見て行う。naui は何もしない。
    select(
        &buttons[2]
            .cast::<UIElement>()
            .expect("RadioButton の要素化"),
    );
    assert_eq!(radio.selected(), Some(2), "あとから選んだほうが残ること");
    assert!(
        !buttons[1]
            .IsChecked()
            .and_then(|value| value.Value())
            .unwrap_or(false),
        "前に選んでいたものは消えること"
    );
    assert_eq!(seen.borrow().as_slice(), [1, 2].as_slice());
    Ok(())
}

/// Tree rows have a `Style` that places their content across the row's full width.
///
/// WinUI's `TreeViewItem` binds the content's horizontal position to
/// `HorizontalContentAlignment` (the default template's `ContentPresenter`). Without
/// this, the text spreads only to the content's width and does not use the rest of
/// the row's width.
///
/// It is not on screen, so the allotted width cannot be measured. This checks only
/// that the `Style` is applied to the rows.
fn tree_rows_stretch_their_content(ui: &Ui) -> Result<()> {
    let tree = ui.tree()?;
    let style = tree
        .native_tree_view()
        .ItemContainerStyle()
        .expect("行の Style が当たっていること");
    assert_eq!(
        style
            .TargetType()
            .expect("TargetType")
            .Name
            .to_string()
            .rsplit('.')
            .next()
            .unwrap_or_default(),
        "TreeViewItem",
        "行そのものへ当たる Style であること"
    );

    // `Style::Setters` は投影に入っていないので、中身の `Stretch` そのものは
    // ここでは見られない (投影を増やすと下流のコンパイルを壊すため増やさない)。
    // 当たっていること自体が消える回帰は、これで捕まえられる。
    Ok(())
}

/// `Align` is applied to the children on the cross axis, not to the Stack's `Grid`
/// itself.
///
/// Setting the `Grid` itself to `Left` would shrink even a Stack with
/// `fill_width()` to its content width, and the elements inside could not receive the
/// parent's width even with Stretch.
fn stack_alignment_keeps_fill_width(ui: &Ui) -> Result<()> {
    let stack = ui.stack(Orientation::Vertical)?;
    stack.set_align(Align::Start);

    let normal = ui.label("通常")?;
    let fill = ui.label("幅いっぱい")?;
    fill.set_sizing(Sizing::fill_width());
    stack.append(&normal);
    stack.append(&fill);

    let panel = native::<Grid>(&stack);
    assert_eq!(
        panel.HorizontalAlignment().expect("Stack の Grid の横配置"),
        HorizontalAlignment::Stretch,
        "Stack の Grid 自身は親の幅を受け取ること"
    );
    assert_eq!(
        native::<TextBlock>(&normal)
            .HorizontalAlignment()
            .expect("通常ラベルの横配置"),
        HorizontalAlignment::Left,
        "通常の子は Stack の Align に従うこと"
    );
    assert_eq!(
        native::<TextBlock>(&fill)
            .HorizontalAlignment()
            .expect("Fill ラベルの横配置"),
        HorizontalAlignment::Stretch,
        "子自身の Fill が Stack の Align より優先されること"
    );

    stack.set_align(Align::Center);
    assert_eq!(
        native::<TextBlock>(&normal)
            .HorizontalAlignment()
            .expect("通常ラベルの横配置"),
        HorizontalAlignment::Center,
        "後から寄せ方を変えても既存の子へ反映されること"
    );
    assert_eq!(
        native::<TextBlock>(&fill)
            .HorizontalAlignment()
            .expect("Fill ラベルの横配置"),
        HorizontalAlignment::Stretch,
        "後から寄せ方を変えても Fill は広がること"
    );
    Ok(())
}

/// Even when the alignment and size are changed after adding children, the Stack's
/// cross-axis alignment is kept. Sizing overwrites the native Alignment, so this
/// checks for regressions when the call order is reversed.
fn stack_alignment_survives_sizing(ui: &Ui) -> Result<()> {
    let stack = ui.stack(Orientation::Vertical)?;
    let child = ui.label("後からサイズ変更")?;
    stack.append(&child);
    stack.set_align(Align::End);

    child.set_sizing(Sizing::fixed(120.0, 24.0));
    assert_eq!(
        native::<TextBlock>(&child)
            .HorizontalAlignment()
            .expect("サイズ固定後の横配置"),
        HorizontalAlignment::Right,
        "固定サイズを後から指定しても Stack の End を保つこと"
    );

    child.set_sizing(Sizing::AUTO);
    assert_eq!(
        native::<TextBlock>(&child)
            .HorizontalAlignment()
            .expect("Auto 後の横配置"),
        HorizontalAlignment::Right,
        "Auto を後から指定しても Stack の End を保つこと"
    );
    Ok(())
}

/// With the `ScrollViewer`'s default (top-left alignment), content that does not
/// scroll horizontally cannot use the viewport's width. With naui's default policy,
/// the horizontal axis is Stretch.
fn scroll_stretches_non_scrolling_content(ui: &Ui) -> Result<()> {
    let scroll = ui.scroll()?;
    let child = ui.stack(Orientation::Vertical)?;
    // 明示的な Auto が先に入っていても、スクロールしない軸は埋める。
    child.set_sizing(Sizing::AUTO);
    scroll.set_child(&child);

    let scroll_native = native::<ScrollViewer>(&scroll);
    assert_eq!(
        scroll_native
            .HorizontalContentAlignment()
            .expect("横の内容配置"),
        HorizontalAlignment::Stretch,
        "横へ送らない内容はビューポート幅へ広がること"
    );
    assert_eq!(
        native::<Grid>(&child)
            .HorizontalAlignment()
            .expect("スクロール内容の横配置"),
        HorizontalAlignment::Stretch,
        "中身自身も横へ広がること"
    );
    Ok(())
}

/// A separator is a `Border` drawing one 1 px edge in the theme's divider color, and
/// it stretches along its direction.
fn separator_is_a_themed_border_line(ui: &Ui) -> Result<()> {
    let line = ui.separator(Orientation::Horizontal)?;
    let border = native::<Border>(&line);
    let edge = border.BorderThickness().expect("BorderThickness");
    assert_eq!(
        (edge.Left, edge.Top, edge.Right, edge.Bottom),
        (0.0, 1.0, 0.0, 0.0)
    );
    assert!(border.BorderBrush().is_ok(), "線の色があること");
    assert_eq!(
        border.HorizontalAlignment().expect("横配置"),
        HorizontalAlignment::Stretch,
        "横線は幅いっぱいに伸びること"
    );

    let upright = ui.separator(Orientation::Vertical)?;
    let border = native::<Border>(&upright);
    let edge = border.BorderThickness().expect("BorderThickness");
    assert_eq!(
        (edge.Left, edge.Top, edge.Right, edge.Bottom),
        (1.0, 0.0, 0.0, 0.0)
    );
    assert_eq!(
        border.VerticalAlignment().expect("縦配置"),
        VerticalAlignment::Stretch,
        "縦線は高さいっぱいに伸びること"
    );
    Ok(())
}

/// A group is a heading above a card, and its content stretches inside the card.
fn group_puts_a_heading_above_a_card(ui: &Ui) -> Result<()> {
    let group = ui.group("表示")?;
    assert_eq!(group.text(), "表示");
    let heading = group.native_heading();
    assert_eq!(heading.Text().expect("見出し").to_string(), "表示");
    assert_eq!(
        heading.Visibility().expect("見出しの表示"),
        Visibility::Visible
    );
    // 支援技術には、見出しを名前に持つグループとして見える。
    assert_eq!(
        automation::control_type(&group.native_element()),
        Some(automation::CONTROL_TYPE_GROUP),
        "グループとして支援技術に見えること"
    );
    assert_eq!(
        accessible_name(&group),
        "表示",
        "見出しがグループの名前になること"
    );
    {
        use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
        use naui_winui3::Microsoft::UI::Xaml::DependencyObject;
        let object = group
            .native_element()
            .cast::<DependencyObject>()
            .expect("DependencyObject");
        assert!(
            AutomationProperties::GetLabeledBy(&object).expect("LabeledBy")
                == heading.cast::<UIElement>().expect("UIElement"),
            "見出しがグループのラベルとして関連付けられること"
        );
    }
    group.set_text("詳細");
    assert_eq!(
        accessible_name(&group),
        "詳細",
        "見出しを変えると名前も変わること"
    );
    group.set_accessible_label(Some("表示の設定"));
    group.set_text("表示");
    assert_eq!(
        accessible_name(&group),
        "表示の設定",
        "指定した読み上げ名は見出しより優先されること"
    );
    group.set_accessible_label(None);
    assert_eq!(accessible_name(&group), "表示");

    let content = ui.stack(Orientation::Vertical)?;
    group.set_child(&content);
    let card = group.native_card();
    let child = card.Child().expect("カードの中身");
    assert!(
        child
            == native::<Grid>(&content)
                .cast::<UIElement>()
                .expect("UIElement"),
        "中身がカードに入ること"
    );
    assert_eq!(
        native::<Grid>(&content)
            .HorizontalAlignment()
            .expect("中身の横配置"),
        HorizontalAlignment::Stretch,
        "中身はカードの幅いっぱいに広がること"
    );
    let padding = card.Padding().expect("Padding");
    assert_eq!(padding.Left, naui_core::DEFAULT_GROUP_PADDING.start);

    group.set_padding(naui_core::Padding::all(4.0));
    assert_eq!(card.Padding().expect("Padding").Top, 4.0);

    group.set_text("");
    assert_eq!(group.text(), "");
    assert_eq!(
        heading.Visibility().expect("見出しの表示"),
        Visibility::Collapsed
    );
    Ok(())
}

/// Even when Sizing is changed after the Scroll's content is placed, Stretch on the
/// axis where horizontal scrolling is disabled is kept. Checks that the parent's
/// state can be reapplied after the child's Sizing.
fn scroll_stretch_survives_sizing(ui: &Ui) -> Result<()> {
    let scroll = ui.scroll()?;
    let child = ui.stack(Orientation::Vertical)?;
    scroll.set_child(&child);
    child.set_sizing(Sizing::AUTO);

    let scroll_native = native::<ScrollViewer>(&scroll);
    assert_eq!(
        scroll_native
            .HorizontalContentAlignment()
            .expect("横の内容配置"),
        HorizontalAlignment::Stretch,
        "横へ送らない内容はビューポート幅へ広がること"
    );
    assert_eq!(
        native::<Grid>(&child)
            .HorizontalAlignment()
            .expect("サイズ変更後のスクロール内容の横配置"),
        HorizontalAlignment::Stretch,
        "Sizing を後から指定しても非スクロール軸の Stretch を保つこと"
    );
    Ok(())
}

/// Even when an element that already belongs to another parent cannot be added, the
/// failed parent's state is not recorded. Checks that the actual parent's state
/// remains after Sizing.
fn failed_parent_operations_keep_layout_state(ui: &Ui) -> Result<()> {
    let first_stack = ui.stack(Orientation::Vertical)?;
    first_stack.set_align(Align::End);
    let second_stack = ui.stack(Orientation::Vertical)?;
    second_stack.set_align(Align::Start);
    let stack_child = ui.label("既存の Stack 子")?;
    first_stack.append(&stack_child);
    // すでに親があるため、ネイティブ側の Append は失敗する。
    second_stack.append(&stack_child);
    stack_child.set_sizing(Sizing::AUTO);
    assert_eq!(
        native::<TextBlock>(&stack_child)
            .HorizontalAlignment()
            .expect("追加失敗後の Stack 子の横配置"),
        HorizontalAlignment::Right,
        "失敗した Stack の寄せ方を後から再適用しないこと"
    );

    let first_scroll = ui.scroll()?;
    first_scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
    let second_scroll = ui.scroll()?;
    second_scroll.set_policy(ScrollPolicy::Always, ScrollPolicy::Auto);
    let scroll_child = ui.stack(Orientation::Vertical)?;
    first_scroll.set_child(&scroll_child);
    // 水平スクロールを許す別の Scroll への SetContent は失敗する。
    second_scroll.set_child(&scroll_child);
    scroll_child.set_sizing(Sizing::AUTO);
    assert_eq!(
        native::<Grid>(&scroll_child)
            .HorizontalAlignment()
            .expect("追加失敗後の Scroll 内容の横配置"),
        HorizontalAlignment::Stretch,
        "失敗した Scroll のポリシーを後から再適用しないこと"
    );
    Ok(())
}

/// Even when an element that already belongs to another parent cannot be added to a
/// Grid, neither the Grid's attached properties nor the Alignment set by the
/// existing parent change.
fn failed_grid_attach_keeps_existing_state(ui: &Ui) -> Result<()> {
    let first_grid = ui.grid()?;
    let second_grid = ui.grid()?;
    let grid_child = ui.label("既存の Grid 子")?;
    let original_cell = GridCell::new(2, 3).span(2, 2);
    first_grid.attach(&grid_child, original_cell);

    // すでに親があるため、ネイティブ側の Append は失敗する。
    second_grid.attach(&grid_child, GridCell::new(0, 0));
    let grid_native = native::<TextBlock>(&grid_child)
        .cast::<FrameworkElement>()
        .expect("Grid 子の FrameworkElement 変換");
    assert_eq!(
        Grid::GetColumn(&grid_native).expect("失敗後の Grid 列"),
        original_cell.column as i32
    );
    assert_eq!(
        Grid::GetRow(&grid_native).expect("失敗後の Grid 行"),
        original_cell.row as i32
    );
    assert_eq!(
        Grid::GetColumnSpan(&grid_native).expect("失敗後の Grid 列 span"),
        original_cell.column_span as i32
    );
    assert_eq!(
        Grid::GetRowSpan(&grid_native).expect("失敗後の Grid 行 span"),
        original_cell.row_span as i32
    );

    let stack = ui.stack(Orientation::Horizontal)?;
    stack.set_align(Align::End);
    let stack_child = ui.label("既存の Stack 子")?;
    stack.append(&stack_child);
    let third_grid = ui.grid()?;
    third_grid.attach(&stack_child, GridCell::new(0, 0));
    assert_eq!(
        native::<TextBlock>(&stack_child)
            .VerticalAlignment()
            .expect("失敗後の Stack 子の縦配置"),
        VerticalAlignment::Bottom,
        "失敗した Grid の中央寄せを既存の Stack 子へ残さないこと"
    );
    Ok(())
}

/// A Tag set through WinUI's escape hatch is not lost by Sizing or by parent
/// container operations.
fn layout_preserves_user_tag(ui: &Ui) -> Result<()> {
    let stack = ui.stack(Orientation::Vertical)?;
    let stack_child = ui.label("Tag を持つ Stack 子")?;
    let stack_native = native::<TextBlock>(&stack_child)
        .cast::<FrameworkElement>()
        .expect("Stack 子の FrameworkElement 変換");
    let user_tag =
        PropertyValue::CreateString(&HSTRING::from("user-stack-tag")).expect("Stack 子の Tag");
    stack_native.SetTag(&user_tag).expect("Stack 子の Tag 設定");
    stack.append(&stack_child);
    stack.set_align(Align::End);
    stack_child.set_sizing(Sizing::AUTO);
    assert_eq!(
        stack_native
            .Tag()
            .expect("Stack 子の Tag 読み出し")
            .cast::<IPropertyValue>()
            .expect("Stack 子の Tag 型")
            .GetString()
            .expect("Stack 子の Tag 文字列")
            .to_string(),
        "user-stack-tag"
    );
    stack.remove(0);

    let scroll = ui.scroll()?;
    let scroll_child = ui.stack(Orientation::Vertical)?;
    let scroll_native = native::<Grid>(&scroll_child)
        .cast::<FrameworkElement>()
        .expect("Scroll 内容の FrameworkElement 変換");
    let user_tag =
        PropertyValue::CreateString(&HSTRING::from("user-scroll-tag")).expect("Scroll 内容の Tag");
    scroll_native
        .SetTag(&user_tag)
        .expect("Scroll 内容の Tag 設定");
    scroll.set_child(&scroll_child);
    scroll_child.set_sizing(Sizing::AUTO);
    assert_eq!(
        scroll_native
            .Tag()
            .expect("Scroll 内容の Tag 読み出し")
            .cast::<IPropertyValue>()
            .expect("Scroll 内容の Tag 型")
            .GetString()
            .expect("Scroll 内容の Tag 文字列")
            .to_string(),
        "user-scroll-tag"
    );
    Ok(())
}

/// The Alignment a Stack set on the cross axis is restored when the child is
/// removed. Otherwise the previous Stack's alignment would linger on the element when
/// it is next placed in a Grid.
fn removing_stack_child_restores_alignment(ui: &Ui) -> Result<()> {
    let stack = ui.stack(Orientation::Vertical)?;
    stack.set_align(Align::End);
    let child = ui.label("親を移る")?;
    stack.append(&child);
    stack.remove(0);

    let grid = ui.grid()?;
    grid.attach(&child, GridCell::new(0, 0));
    assert_eq!(
        native::<TextBlock>(&child)
            .HorizontalAlignment()
            .expect("Grid へ移した子の横配置"),
        HorizontalAlignment::Stretch,
        "Stack の Right が次の親へ持ち越されないこと"
    );
    Ok(())
}

/// Whether the element has a local value for `HorizontalAlignment` and
/// `VerticalAlignment`, in that order.
fn local_alignment(element: &FrameworkElement) -> (bool, bool) {
    let unset = DependencyProperty::UnsetValue()
        .expect("UnsetValue")
        .cast::<windows_core::IUnknown>()
        .expect("IUnknown");
    let has_local = |property: DependencyProperty| {
        let local = element
            .ReadLocalValue(&property)
            .expect("ローカル値")
            .cast::<windows_core::IUnknown>()
            .expect("IUnknown");
        local.as_raw() != unset.as_raw()
    };
    (
        has_local(FrameworkElement::HorizontalAlignmentProperty().expect("横配置のプロパティ")),
        has_local(FrameworkElement::VerticalAlignmentProperty().expect("縦配置のプロパティ")),
    )
}

/// A child whose alignment the app never set gets no local alignment left behind
/// when it leaves a container.
///
/// A `Button`'s style says `Left` / `Center`, but the style only applies in the
/// live tree. Writing back the value read before that would leave the property's
/// default `Stretch` as a local value, which beats the style, so the button would
/// look different from a fresh one. Off screen (and in CI) the template never
/// applies, so this compares local values instead of the effective ones.
fn removed_child_leaves_no_local_alignment(ui: &Ui) -> Result<()> {
    let fresh = ui.button("新しい")?;
    assert_eq!(
        local_alignment(&native::<FrameworkElement>(&fresh)),
        (false, false),
        "作ったばかりのボタンには揃えのローカル値が無いこと"
    );

    let vertical = ui.stack(Orientation::Vertical)?;
    let button = ui.button("縦の Stack")?;
    vertical.append(&button);
    assert!(
        local_alignment(&native::<FrameworkElement>(&button)).0,
        "縦の Stack の中では横の揃えを Stack が書くこと"
    );
    vertical.remove(0);
    assert_eq!(
        local_alignment(&native::<FrameworkElement>(&button)),
        (false, false),
        "縦の Stack から外したボタンに揃えのローカル値を残さないこと"
    );

    let horizontal = ui.stack(Orientation::Horizontal)?;
    let button = ui.button("横の Stack")?;
    horizontal.append(&button);
    horizontal.remove(0);
    assert_eq!(
        local_alignment(&native::<FrameworkElement>(&button)),
        (false, false),
        "横の Stack から外したボタンに揃えのローカル値を残さないこと"
    );

    let scroll = ui.scroll()?;
    let button = ui.button("Scroll")?;
    scroll.set_child(&button);
    assert!(
        local_alignment(&native::<FrameworkElement>(&button)).0,
        "横へ送らない Scroll の中では横の揃えを Scroll が書くこと"
    );
    scroll.set_child(&ui.label("差し替え")?);
    assert_eq!(
        local_alignment(&native::<FrameworkElement>(&button)),
        (false, false),
        "Scroll から外したボタンに揃えのローカル値を残さないこと"
    );

    // 利用者が Sizing で決めた揃えは、外したあとも残す。
    let sized = ui.button("Sizing 済み")?;
    sized.set_sizing(Sizing::AUTO);
    let stack = ui.stack(Orientation::Vertical)?;
    stack.set_align(Align::End);
    stack.append(&sized);
    stack.remove(0);
    let sized_native = native::<FrameworkElement>(&sized);
    assert_eq!(
        local_alignment(&sized_native),
        (true, true),
        "Sizing で書いた揃えはローカル値のまま残ること"
    );
    assert_eq!(
        sized_native.HorizontalAlignment().expect("横配置"),
        HorizontalAlignment::Left,
        "Sizing の Left へ戻ること"
    );
    Ok(())
}

fn stack_keeps_children(ui: &Ui) -> Result<()> {
    let stack = ui.stack(Orientation::Vertical)?;
    {
        // Rust 側のハンドルはここで落ちる。ネイティブの子は残るはず。
        let label = ui.label("残る")?;
        stack.append(&label);
        stack.append(&ui.button("押す")?);
        stack.append(&ui.checkbox("入れる")?);
    }
    assert_eq!(stack.len(), 3);

    let children = native::<Grid>(&stack).Children().expect("子の一覧");
    assert_eq!(children.Size().unwrap_or(0), 3, "ネイティブ側にも 3 つ");
    let first = children
        .GetAt(0)
        .expect("先頭の子")
        .cast::<TextBlock>()
        .expect("先頭は TextBlock");
    assert_eq!(
        first.Text().expect("文字列").to_string(),
        "残る",
        "ハンドルを落としても中身が生きていること"
    );
    Ok(())
}

/// The kinds of a Stack's main-axis tracks, in order.
fn stack_tracks(stack: &Grid, vertical: bool) -> Vec<GridUnitType> {
    if vertical {
        let definitions = stack.RowDefinitions().expect("行の定義");
        (0..definitions.Size().expect("行の数"))
            .map(|i| {
                definitions
                    .GetAt(i)
                    .expect("行")
                    .Height()
                    .expect("高さ")
                    .GridUnitType
            })
            .collect()
    } else {
        let definitions = stack.ColumnDefinitions().expect("列の定義");
        (0..definitions.Size().expect("列の数"))
            .map(|i| {
                definitions
                    .GetAt(i)
                    .expect("列")
                    .Width()
                    .expect("幅")
                    .GridUnitType
            })
            .collect()
    }
}

/// A Stack is a `Grid` with one track per shown child: `Star` for `Fill` on the main
/// axis (a `Spacer` included), `Auto` otherwise. A hidden child shares the track
/// before it, so it takes neither leftover space nor the spacing around a track. A
/// `Fill` given after adding, showing a child again and removing one all lay it out
/// again.
fn stack_gives_fill_children_star_tracks(ui: &Ui) -> Result<()> {
    const AUTO: GridUnitType = GridUnitType::Auto;
    const STAR: GridUnitType = GridUnitType::Star;

    let stack = ui.stack(Orientation::Horizontal)?;
    let first = ui.label("先頭")?;
    let spacer = ui.spacer()?;
    let hidden = ui.button("隠す")?;
    hidden.set_sizing(Sizing::fill());
    hidden.set_visible(false);
    let last = ui.button("末尾")?;
    stack.append(&first);
    stack.append(&spacer);
    stack.append(&hidden);
    stack.append(&last);

    let grid = native::<Grid>(&stack);
    let columns = || {
        [&first as &dyn Widget, &spacer, &hidden, &last]
            .map(|widget| Grid::GetColumn(&native::<FrameworkElement>(widget)).expect("列"))
    };
    assert_eq!(
        stack_tracks(&grid, false),
        [AUTO, STAR, AUTO],
        "Spacer だけが Star で、隠した子は列を持たないこと"
    );
    assert_eq!(columns(), [0, 1, 1, 2], "隠した子は前の子の列に入ること");
    assert_eq!(
        stack_tracks(&grid, true),
        [],
        "交差軸は暗黙の 1 本のままのこと"
    );

    hidden.set_visible(true);
    assert_eq!(
        stack_tracks(&grid, false),
        [AUTO, STAR, STAR, AUTO],
        "見せ直すと Fill の子が自分の Star の列を持つこと"
    );
    assert_eq!(columns(), [0, 1, 2, 3]);

    first.set_sizing(Sizing::fill_width());
    last.set_sizing(Sizing::fill_height());
    assert_eq!(
        stack_tracks(&grid, false),
        [STAR, STAR, STAR, AUTO],
        "追加の後の主軸の Fill は Star にし、交差軸だけの Fill は Auto のままのこと"
    );

    stack.remove(1);
    assert_eq!(
        stack_tracks(&grid, false),
        [STAR, STAR, AUTO],
        "外すと列を詰めること"
    );

    let column = ui.stack(Orientation::Vertical)?;
    let body = ui.label("本文")?;
    body.set_sizing(Sizing::fill_height());
    column.append(&ui.label("見出し")?);
    column.append(&body);
    let column_grid = native::<Grid>(&column);
    assert_eq!(
        stack_tracks(&column_grid, true),
        [AUTO, STAR],
        "縦のスタックでは高さの Fill が Star の行になること"
    );
    assert_eq!(stack_tracks(&column_grid, false), []);
    Ok(())
}

/// Switching a Stack's orientation moves its tracks to the other axis, gives back
/// the alignment the previous cross axis overrode and applies `Align` to the new one,
/// ending up as a Stack made in that direction would.
fn stack_switches_orientation(ui: &Ui) -> Result<()> {
    const AUTO: GridUnitType = GridUnitType::Auto;
    const STAR: GridUnitType = GridUnitType::Star;

    let build = |orientation: Orientation| -> Result<_> {
        let stack = ui.stack(orientation)?;
        stack.set_align(Align::End);
        let label = ui.label("前")?;
        let wide = ui.button("広がる")?;
        wide.set_sizing(Sizing::fill_width());
        stack.append(&label);
        stack.append(&wide);
        Ok((stack, label, wide))
    };
    let placement = |widget: &dyn Widget| {
        let element = native::<FrameworkElement>(widget);
        (
            element.HorizontalAlignment().expect("横配置"),
            element.VerticalAlignment().expect("縦配置"),
            Grid::GetRow(&element).expect("行"),
            Grid::GetColumn(&element).expect("列"),
        )
    };

    let (stack, label, wide) = build(Orientation::Vertical)?;
    let grid = native::<Grid>(&stack);
    assert_eq!(
        stack_tracks(&grid, true),
        [AUTO, AUTO],
        "縦並びでは幅の Fill は行を Star にしないこと"
    );

    stack.set_orientation(Orientation::Horizontal);
    assert_eq!(stack.orientation(), Orientation::Horizontal);
    assert_eq!(
        stack_tracks(&grid, false),
        [AUTO, STAR],
        "横並びでは幅の Fill が Star の列を持つこと"
    );
    assert_eq!(stack_tracks(&grid, true), [], "前の主軸の行を残さないこと");
    // Keep the reference Stack alive: dropping it restores its children's alignment
    // and clears their parent layout, so they would no longer be a valid reference.
    let (_horizontal_stack, made_label, made_wide) = build(Orientation::Horizontal)?;
    assert_eq!(
        placement(&label),
        placement(&made_label),
        "横で作ったのと同じ配置になること"
    );
    assert_eq!(placement(&wide), placement(&made_wide));
    assert_eq!(
        native::<FrameworkElement>(&label)
            .VerticalAlignment()
            .expect("縦配置"),
        VerticalAlignment::Bottom,
        "揃えが新しい交差軸に効くこと"
    );

    stack.set_orientation(Orientation::Vertical);
    assert_eq!(stack_tracks(&grid, true), [AUTO, AUTO]);
    assert_eq!(stack_tracks(&grid, false), [], "前の主軸の列を残さないこと");
    let (_vertical_stack, made_label, made_wide) = build(Orientation::Vertical)?;
    assert_eq!(
        placement(&label),
        placement(&made_label),
        "縦へ戻せば縦で作ったのと同じ配置になること"
    );
    assert_eq!(placement(&wide), placement(&made_wide));
    Ok(())
}

/// A child taken out of a Stack does not keep its row number. Otherwise, in a `Grid`
/// that places its children without setting a row (a window's content row, for
/// example), it would land in a row that is not there.
fn removing_stack_child_resets_its_track(ui: &Ui) -> Result<()> {
    let stack = ui.stack(Orientation::Vertical)?;
    stack.append(&ui.label("一")?);
    let child = ui.label("二")?;
    stack.append(&child);
    let element = native::<FrameworkElement>(&child);
    assert_eq!(Grid::GetRow(&element).expect("行"), 1);

    stack.remove(1);
    assert_eq!(
        Grid::GetRow(&element).expect("外した後の行"),
        0,
        "remove で行を戻すこと"
    );

    stack.append(&child);
    assert_eq!(Grid::GetRow(&element).expect("戻した後の行"), 1);
    stack.clear();
    assert_eq!(
        Grid::GetRow(&element).expect("clear の後の行"),
        0,
        "clear で行を戻すこと"
    );
    assert_eq!(
        stack_tracks(&native::<Grid>(&stack), true),
        [],
        "clear で行の定義も無くなること"
    );
    Ok(())
}

/// A child that spanned cells in a `Grid` takes one track in a Stack. A span of 2
/// would also cover the next child's column, so the two would overlap.
fn grid_span_does_not_follow_into_a_stack(ui: &Ui) -> Result<()> {
    let grid = ui.grid()?;
    let child = ui.button("2 列にまたがる")?;
    grid.attach(&child, GridCell::new(0, 0).span(2, 2));
    grid.remove(GridCell::new(0, 0));

    let stack = ui.stack(Orientation::Horizontal)?;
    let next = ui.button("後ろ")?;
    stack.append(&child);
    stack.append(&next);
    let element = native::<FrameworkElement>(&child);
    assert_eq!(
        (
            Grid::GetColumnSpan(&element).expect("列の結合"),
            Grid::GetRowSpan(&element).expect("行の結合"),
        ),
        (1, 1),
        "Grid の結合を Stack へ持ち込まないこと"
    );
    assert_eq!(
        (
            Grid::GetColumn(&element).expect("移した子の列"),
            Grid::GetColumn(&native::<FrameworkElement>(&next)).expect("後ろの子の列"),
        ),
        (0, 1),
        "移した子と後ろの子が別の列に入ること"
    );
    Ok(())
}

/// A grid cell centers an `Auto` child vertically. That holds when the child's size
/// is specified after attaching (`apply_sizing` sets the alignment too), and is not
/// carried along when the child leaves the grid: in a `Scroll` or a window it would
/// stay centered instead of taking the top.
fn grid_cell_placement_follows_the_child(ui: &Ui) -> Result<()> {
    let grid = ui.grid()?;
    let child = ui.label("マスの中")?;
    grid.attach(&child, GridCell::new(1, 1));
    let element = native::<FrameworkElement>(&child);
    child.set_sizing(Sizing::fixed(80.0, 20.0));
    assert_eq!(
        element.VerticalAlignment().expect("縦の寄せ方"),
        VerticalAlignment::Center,
        "置いたあとに大きさを決めてもマスの中央に置くこと"
    );

    grid.remove(GridCell::new(1, 1));
    assert_eq!(
        element.VerticalAlignment().expect("外したあとの縦の寄せ方"),
        VerticalAlignment::Top,
        "外したらマスのための寄せ方を残さないこと"
    );
    assert_eq!(
        (
            Grid::GetColumn(&element).expect("列"),
            Grid::GetRow(&element).expect("行"),
        ),
        (0, 0),
        "外したらマスの位置を残さないこと"
    );
    Ok(())
}

/// Adding a maximum after attaching wraps the child, but its old cell properties
/// are still on the child itself. Both removal paths must reset those properties
/// even when the child has to be released from a wrapper first.
fn removing_capped_grid_child_resets_placement(ui: &Ui) -> Result<()> {
    for clear in [false, true] {
        for capped in [false, true] {
            for fill_height in [false, true] {
                let grid = ui.grid()?;
                let child = ui.label("移す子")?;
                let cell = GridCell::new(1, 2).span(2, 3);
                grid.attach(&child, cell);
                let sizing = if fill_height {
                    Sizing::fill()
                } else {
                    Sizing::fill_width()
                };
                child.set_sizing(if capped {
                    sizing.max_width(80.0)
                } else {
                    sizing
                });

                if clear {
                    grid.clear();
                } else {
                    grid.remove(cell);
                }
                let element = native::<FrameworkElement>(&child);
                assert_eq!(
                    (
                        Grid::GetColumn(&element).expect("列"),
                        Grid::GetRow(&element).expect("行"),
                        Grid::GetColumnSpan(&element).expect("列の結合"),
                        Grid::GetRowSpan(&element).expect("行の結合"),
                    ),
                    (0, 0, 1, 1),
                    "外した子にマスの配置を残さない: clear={clear}, capped={capped}, fill_height={fill_height}"
                );
                assert_eq!(
                    element.VerticalAlignment().expect("縦の寄せ方"),
                    if fill_height {
                        VerticalAlignment::Stretch
                    } else {
                        VerticalAlignment::Top
                    },
                    "外した子自身の Sizing を保つこと"
                );
                assert!(grid.is_empty(), "元の Grid から外れていること");
                // A raw panel does not repair the cell properties for us. Appending
                // also proves that the former wrapper no longer owns the child.
                let other = Grid::new().expect("移動先の Grid");
                let children = other.Children().expect("移動先の子一覧");
                children
                    .Append(&child.native_element())
                    .expect("外した子をほかの親へ追加できること");
                children.Clear().expect("移動先から外す");
            }
        }
    }
    Ok(())
}

/// The space actually handed out: a `Spacer` pushes the button after it to the
/// right edge, a vertical `Spacer` pushes the last label to the bottom, and a hidden
/// child leaves no doubled spacing.
///
/// Messages are pumped until it is laid out. In environments where it never is (CI),
/// it passes without checking.
fn stack_hands_leftover_space_to_fill_and_spacer(ui: &Ui) -> Result<()> {
    const SPACING: f64 = 10.0;

    let window = ui.window("余り", 400.0, 300.0)?;
    let root = ui.stack(Orientation::Vertical)?;
    root.set_sizing(Sizing::fill());
    root.set_spacing(SPACING);

    let bar = ui.stack(Orientation::Horizontal)?;
    bar.set_sizing(Sizing::fill_width());
    let start = ui.button("左")?;
    let end = ui.button("右")?;
    bar.append(&start);
    bar.append(&ui.spacer()?);
    bar.append(&end);

    let above = ui.label("上")?;
    let hidden = ui.label("隠す")?;
    hidden.set_visible(false);
    let below = ui.label("下")?;
    let footer = ui.label("足")?;
    root.append(&bar);
    root.append(&above);
    root.append(&hidden);
    root.append(&below);
    root.append(&ui.spacer()?);
    root.append(&footer);
    window.set_child(&root);
    window.show();

    let element = |widget: &dyn Widget| native::<FrameworkElement>(widget);
    let (bar_element, end_element) = (element(&bar), element(&end));
    let (root_element, footer_element) = (element(&root), element(&footer));
    let (above_element, below_element) = (element(&above), element(&below));
    // 親の中での位置 (x, y) と大きさ (幅, 高さ)。
    let bounds = |element: &FrameworkElement| {
        let offset = element
            .cast::<UIElement>()
            .and_then(|element| element.ActualOffset())
            .expect("位置");
        (
            f64::from(offset.X),
            f64::from(offset.Y),
            element.ActualWidth().unwrap_or(0.0),
            element.ActualHeight().unwrap_or(0.0),
        )
    };
    let laid_out = || {
        [&root_element, &end_element, &footer_element]
            .iter()
            .all(|element| element.ActualWidth().unwrap_or(0.0) > 0.0)
    };
    pump_until(SCROLL_LAYOUT_TIMEOUT, laid_out);

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !laid_out() {
            println!("     (中身に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let (end_x, _, end_width, _) = bounds(&end_element);
        let bar_width = bar_element.ActualWidth().unwrap_or(0.0);
        assert!(
            (end_x + end_width - bar_width).abs() < 1.0,
            "Spacer の後のボタンが右端に付くこと: {} / {bar_width}",
            end_x + end_width
        );

        let (_, footer_y, _, footer_height) = bounds(&footer_element);
        let root_height = root_element.ActualHeight().unwrap_or(0.0);
        assert!(
            (footer_y + footer_height - root_height).abs() < 1.0,
            "縦の Spacer の後のラベルが下端に付くこと: {} / {root_height}",
            footer_y + footer_height
        );

        let (_, above_y, _, above_height) = bounds(&above_element);
        let (_, below_y, _, _) = bounds(&below_element);
        let gap = below_y - (above_y + above_height);
        assert!(
            (gap - SPACING).abs() < 0.5,
            "隠した子の両側に間隔を重ねないこと: {gap}"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

fn widgets_expose_accessible_names(ui: &Ui) -> Result<()> {
    // WinUI は Content に置いた TextBlock の文字列を読み上げ名にする。
    // naui はラベルをそこへ入れているので、支援技術から名前が読める。
    let button = ui.button("保存")?;
    assert_eq!(accessible_name(&button), "保存", "ボタンの読み上げ名");

    let checkbox = ui.checkbox("同意する")?;
    assert_eq!(
        accessible_name(&checkbox),
        "同意する",
        "チェックボックスの読み上げ名"
    );

    let label = ui.label("見出し")?;
    assert_eq!(accessible_name(&label), "見出し", "ラベルの読み上げ名");
    Ok(())
}

/// The window root has three rows, "title bar → menu bar → content", and toasts are
/// overlaid on the content row (the third). If the overlay target kept an old number
/// when a row was added, the toast would go into the menu bar row (`Auto`) and push
/// the content down.
///
/// The overlay target is decided right when the toast is shown, so the check is done
/// inside the setup. `run_for_test` removes the content of every window built in the
/// setup right after it, so the root `Grid` cannot be read after a round. This window
/// is not closed either, and is left to the app's exit.
fn toast_overlays_the_content_below_the_menu_bar(ui: &Ui) -> Result<Deferred> {
    let window = ui.window("トースト", 320.0, 240.0)?;
    let stack = ui.stack(Orientation::Vertical)?;
    stack.append(&ui.label("中身")?);
    window.set_child(&stack);
    let menu_bar = ui.menu_bar()?;
    menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規"])]);
    window.set_menu_bar(&menu_bar);
    window.show();

    // 重ね先は「最後に出したウィンドウ」なので、出してから重ねる。
    let toast = ui.toast("保存しました")?;
    toast.show();

    let rows = window
        .native_window()
        .Content()
        .expect("ウィンドウの中身")
        .cast::<Grid>()
        .expect("根は Grid")
        .Children()
        .expect("根の子");
    // 行ごとの子。XAML は子を行の順に並べている。
    let row = |index: u32| -> Vec<UIElement> {
        let children = rows
            .GetAt(index)
            .expect("行")
            .cast::<Grid>()
            .expect("行は Grid")
            .Children()
            .expect("行の子");
        (0..children.Size().expect("子の数"))
            .map(|i| children.GetAt(i).expect("子"))
            .collect()
    };

    let toast_element = toast.native_element();
    assert!(toast.is_visible(), "トーストが出ていること");
    // 中身に重なるので、下が透けない背景を持つこと (InfoBar の既定はほぼ透明)。
    let background = toast_element
        .cast::<naui_winui3::Microsoft::UI::Xaml::Controls::Control>()
        .and_then(|control| control.Background())
        .and_then(|brush| brush.cast::<SolidColorBrush>())
        .and_then(|brush| brush.Color())
        .expect("トーストの背景は単色のブラシ");
    assert_eq!(background.A, 0xff, "トーストの背景は不透明: {background:?}");
    assert!(
        row(2).contains(&toast_element),
        "トーストは中身の行に重なること"
    );
    assert!(
        !row(1).contains(&toast_element),
        "メニューバーの行には入らないこと"
    );
    let panel = menu_bar
        .native_panel()
        .cast::<UIElement>()
        .expect("StackPanel の要素化");
    assert_eq!(
        row(1),
        vec![panel],
        "メニューバーの行にはメニューバーだけが入ること"
    );

    toast.dismiss();
    window.clear_menu_bar();
    assert_eq!(row(1).len(), 0, "外すとメニューバーの行は空になること");

    // 確かめることはもう無い。ウィンドウは `Ui` が持ち、アプリの終了で畳まれる。
    Ok(Box::new(|| Ok(())))
}

/// The toast's action button, found in its visual tree by its label. `None` until the
/// `InfoBar`'s template is applied.
fn toast_action_button(toast: &naui_windows::Toast, label: &str) -> Option<XamlButton> {
    use naui_winui3::Microsoft::UI::Xaml::DependencyObject;
    use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;

    fn find(object: &DependencyObject, label: &str) -> Option<XamlButton> {
        if let Ok(button) = object.cast::<XamlButton>() {
            let text = button
                .Content()
                .and_then(|content| content.cast::<TextBlock>())
                .and_then(|text| text.Text());
            if text.is_ok_and(|text| text == label) {
                return Some(button);
            }
        }
        let count = VisualTreeHelper::GetChildrenCount(object).unwrap_or(0);
        (0..count)
            .filter_map(|index| VisualTreeHelper::GetChild(object, index).ok())
            .find_map(|child| find(&child, label))
    }
    find(&toast.native_element().cast().ok()?, label)
}

/// A window with two buttons, where focus is to go back to the second: WinUI's own pick,
/// once the focused element leaves the tree, is the first.
fn with_toast_focus_window(
    ui: &Ui,
    title: &str,
    scenario: impl FnOnce(&naui_windows::Window, &naui_windows::Button, &naui_windows::Button),
) -> Result<()> {
    let window = ui.window(title, 360.0, 240.0)?;
    let stack = ui.stack(Orientation::Vertical)?;
    let first = ui.button("先頭")?;
    let origin = ui.button("元の場所")?;
    stack.append(&first);
    stack.append(&origin);
    window.set_child(&stack);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        scenario(&window, &first, &origin);
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// When a toast goes away with focus on its action button — time running out, `dismiss`,
/// or a `High` toast putting it back in the queue — focus goes back to the element it came from, in the
/// same `FocusState`, not to the first element of the window.
fn toast_puts_focus_back_where_it_came_from(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;

    with_toast_focus_window(
        ui,
        "トーストのフォーカス",
        |_window, first, origin| {
            let state = |widget: &dyn Widget| {
                native::<Control>(widget)
                    .FocusState()
                    .unwrap_or(FocusState::Unfocused)
            };
            // 時間切れは、操作ボタンがフォーカスを取り、元の場所の LostFocus が届いたのを
            // 確かめるまで消えてはいけない (先に消えると戻り先を覚えていない)。出した後の
            // `set_timeout` は効かないので、確かめるまでに回しうる時間
            // (FOCUS_TIMEOUT + 300ms) より長くしておく。遅いランナーでは 0.8 秒で足りなかった。
            let expiry = FOCUS_TIMEOUT + Duration::from_secs(1);
            for way in ["時間切れ", "dismiss", "High に譲る"] {
                pump_until(FOCUS_TIMEOUT, || {
                    native::<XamlButton>(origin)
                        .Focus(FocusState::Keyboard)
                        .unwrap_or(false)
                });
                let toast = ui.toast("消しました").expect("トースト");
                toast.set_actions(&["元に戻す"]);
                toast.set_timeout(if way == "時間切れ" {
                    expiry.as_secs_f64()
                } else {
                    0.0
                });
                toast.show();
                let mut action = None;
                pump_until(FOCUS_TIMEOUT, || {
                    action = toast_action_button(&toast, "元に戻す");
                    action
                        .as_ref()
                        .is_some_and(|b| b.Focus(FocusState::Keyboard).unwrap_or(false))
                });
                let on_action = action
                    .as_ref()
                    .and_then(|b| b.FocusState().ok())
                    .is_some_and(|s| s == FocusState::Keyboard);
                if !on_action {
                    println!(
                        "     (操作ボタンがフォーカスを受けられない環境なので、確かめずに通す)"
                    );
                    toast.dismiss();
                    return;
                }
                // 元の場所の LostFocus は遅れて届くので、届くまで回す。
                pump_until(Duration::from_millis(300), || false);
                assert!(toast.is_visible(), "{way}: 消す前はトーストが出ていること");

                let replacement = ui.toast("別の知らせ").expect("トースト");
                replacement.set_timeout(0.0);
                replacement.set_priority(naui_core::ToastPriority::High);
                match way {
                    "時間切れ" => {
                        pump_until(expiry + Duration::from_secs(5), || !toast.is_visible())
                    }
                    "dismiss" => toast.dismiss(),
                    _ => replacement.show(),
                }
                assert!(!toast.is_visible(), "{way}: トーストが消えていること");
                // WinUI が外した要素のフォーカスを後から動かしても分かるよう、少し回す。
                pump_until(Duration::from_millis(300), || false);
                assert_eq!(
                    state(origin),
                    FocusState::Keyboard,
                    "{way}: 元の場所へキーボードのフォーカスが戻ること"
                );
                assert_eq!(
                    state(first),
                    FocusState::Unfocused,
                    "{way}: 窓の先頭へは飛ばないこと"
                );
                // High に譲ったものは列の先頭で待っているので、先に列から外す。
                toast.dismiss();
                replacement.dismiss();
            }
        },
    )
}

/// The case the bug was found with: Tab from the last button into the toast's action
/// button and press Enter. `on_action` runs and focus goes back to that button.
fn toast_action_by_keys_puts_focus_back(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::{FocusState, RoutedEventHandler, UIElement};
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_TAB};

    with_toast_focus_window(
        ui,
        "トーストをキーで押す",
        |window, first, origin| {
            let state = |widget: &dyn Widget| {
                native::<Control>(widget)
                    .FocusState()
                    .unwrap_or(FocusState::Unfocused)
            };
            if bring_to_front(window).is_none() {
                return;
            }
            let toast = ui.toast("消しました").expect("トースト");
            toast.set_actions(&["元に戻す"]);
            toast.set_timeout(0.0);
            let acted = Rc::new(Cell::new(false));
            toast.on_action({
                let acted = acted.clone();
                move |index| acted.set(index == 0)
            });
            pump_until(FOCUS_TIMEOUT, || {
                native::<XamlButton>(origin)
                    .Focus(FocusState::Keyboard)
                    .unwrap_or(false)
            });
            toast.show();
            pump_until(FOCUS_TIMEOUT, || {
                toast_action_button(&toast, "元に戻す").is_some()
            });
            // naui は `LostFocus` で戻り先を覚える。フォーカスが移ったあとに遅れて届くので、
            // それを待ってから Enter を押す。
            let left = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let _ = native::<UIElement>(origin).LostFocus(&RoutedEventHandler::new({
                let left = left.clone();
                move |_, _| {
                    left.store(true, std::sync::atomic::Ordering::Relaxed);
                    Ok(())
                }
            }));
            let outcome = (|| {
                press_nav_key(&[], VK_TAB)?;
                let on_action = || {
                    toast_action_button(&toast, "元に戻す")
                        .and_then(|b| b.FocusState().ok())
                        .is_some_and(|s| s != FocusState::Unfocused)
                };
                pump_until(Duration::from_secs(1), on_action);
                if !on_action() {
                    println!("     (Tab で操作ボタンへ入らない環境なので、確かめずに通す)");
                    return None;
                }
                pump_until(Duration::from_secs(1), || {
                    left.load(std::sync::atomic::Ordering::Relaxed)
                });
                press_nav_key(&[], VK_RETURN)?;
                Some(())
            })();
            if outcome.is_none() {
                toast.dismiss();
                return;
            }
            pump_until(Duration::from_millis(300), || false);
            assert!(acted.get(), "Enter で on_action が届くこと");
            assert!(!toast.is_visible(), "押すとトーストが消えること");
            assert_eq!(
                state(origin),
                FocusState::Keyboard,
                "Tab で入る前のボタンへキーボードのフォーカスが戻ること"
            );
            assert_eq!(
                state(first),
                FocusState::Unfocused,
                "窓の先頭へは飛ばないこと"
            );
        },
    )
}

fn window_lifecycle(ui: &Ui) -> Result<Deferred> {
    let window = ui.window("テスト", 320.0, 240.0)?;
    assert_eq!(window.title(), "テスト");
    window.set_title("別の題");
    assert_eq!(window.title(), "別の題");
    assert!(!window.is_visible(), "出すまでは見えないこと");

    let stack = ui.stack(Orientation::Vertical)?;
    stack.append(&ui.label("中身")?);
    window.set_child(&stack);
    window.show();

    Ok(Box::new(move || {
        // 出したことを先に確かめる。ここを飛ばすと、はじめから見えていない
        // ウィンドウを閉じただけでも「閉じたら見えない」が成り立ってしまう。
        assert!(window.is_visible(), "出したら見えること");
        window.close();
        assert!(!window.is_visible(), "閉じたら見えないこと");
        Ok(())
    }))
}

/// When the user closes one of several windows, only that window is wound down; the
/// others keep their content and the app keeps running. It used to tear down every
/// window's content (and the `Ui`'s tasks) on any window's `Closing`, leaving the
/// other windows black and empty.
///
/// WinUI raises the `AppWindow`'s `Closing` only for the user's close (not for
/// `Window::Close`), so this sends `WM_CLOSE` the way UI Automation's
/// `WindowPattern.Close` does. `run_for_test` clears every window built in the setup
/// right after it, so the windows are created in the check, inside the event loop.
/// The window left open is closed from code at the end, which does not raise
/// `Closing`; other async cases leave their windows open, so it is not the last.
fn closing_one_window_keeps_the_others(ui: &Ui) -> Result<Deferred> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CLOSE};

    let ui = ui.clone();
    Ok(Box::new(move || {
        let open = |title: &str| -> Result<naui_windows::Window> {
            let window = ui.window(title, 320.0, 240.0)?;
            let stack = ui.stack(Orientation::Vertical)?;
            stack.append(&ui.button(title)?);
            window.set_child(&stack);
            window.show();
            Ok(window)
        };
        let first = open("1 枚目")?;
        let second = open("2 枚目")?;

        let replies = Rc::new(RefCell::new(vec![
            naui_core::CloseResponse::KeepOpen,
            naui_core::CloseResponse::Close,
        ]));
        let asked = Rc::new(Cell::new(0));
        first.on_close_request({
            let replies = replies.clone();
            let asked = asked.clone();
            move || {
                asked.set(asked.get() + 1);
                replies.borrow_mut().remove(0)
            }
        });

        let native = first
            .native_window()
            .cast::<naui_winui3::IWindowNative>()
            .expect("IWindowNative");
        // SAFETY: このウィンドウが生きている間の HWND を UI スレッドで使う。
        let hwnd = unsafe { native.WindowHandle() }.expect("HWND");
        let close_by_user = || {
            // SAFETY: 引数の無いメッセージを UI スレッドから送るだけ。
            unsafe {
                SendMessageW(hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0)));
            }
        };
        // 中身が外れていると `Content` は空 (`Err`) で返る。
        let has_content = |window: &naui_windows::Window| window.native_window().Content().is_ok();

        // 閉じないと答えたら、どちらの窓もそのまま。
        close_by_user();
        assert_eq!(asked.get(), 1, "閉じる確認が呼ばれること");
        assert!(has_content(&first), "閉じないと答えた窓は中身が残ること");
        assert!(first.is_visible(), "閉じないと答えた窓は見えたままのこと");
        assert!(has_content(&second), "閉じないと答えたらほかの窓もそのまま");

        // 閉じると答えたら、その窓だけが畳まれる。
        close_by_user();
        assert_eq!(asked.get(), 2, "2 度目の閉じる確認が呼ばれること");
        assert!(
            has_content(&second),
            "1 枚を閉じても残りの窓の中身は外れないこと"
        );
        assert!(second.is_visible(), "残りの窓は見えたままのこと");
        assert!(
            ui.tasks().channel(|()| {}).send(()).is_ok(),
            "1 枚を閉じてもアプリの仕事の受け口は畳まれないこと"
        );
        // 壊れた窓の `Visible` は読めず、覚えておいた値が返る。
        assert!(!first.is_visible(), "閉じた窓は見えないこと");

        second.close();
        Ok(())
    }))
}

/// The system draws the title bar's buttons, so `RequestedTheme` on the XAML root does
/// not reach them; the theme has to be handed to `AppWindowTitleBar.PreferredTheme`.
/// The colors themselves can only be seen on a real screen, so this checks that the
/// theme is handed over both when creating a window and when switching at runtime.
///
/// Older runtimes that naui still supports have no `PreferredTheme`. There the buttons
/// stay in the OS theme's colors, so only check that switching the theme still works.
fn title_bar_buttons_follow_the_theme(ui: &Ui) -> Result<()> {
    let read_preferred = |window: &naui_windows::Window| {
        window
            .native_window()
            .AppWindow()
            .and_then(|window| window.TitleBar())
            .and_then(|bar| bar.PreferredTheme())
    };
    let preferred =
        |window: &naui_windows::Window| read_preferred(window).expect("タイトルバーのテーマ");

    let window = ui.window("テーマ", 320.0, 240.0)?;
    if matches!(read_preferred(&window), Err(error) if error.code() == E_NOINTERFACE) {
        println!("     (PreferredTheme が無いランタイムなので、ボタンのテーマは確かめずに通す)");
        window.set_theme(Theme::Light)?;
        window.set_theme(Theme::System)?;
        window.close();
        return Ok(());
    }
    assert_eq!(preferred(&window), TitleBarTheme::UseDefaultAppMode);
    // 中身を載せるとタイトルバーの中まで広げるので、そのあとの切り替えを確かめる。
    window.set_child(&ui.label("中身")?);
    for (theme, expected) in [
        (Theme::Light, TitleBarTheme::Light),
        (Theme::Dark, TitleBarTheme::Dark),
        (Theme::System, TitleBarTheme::UseDefaultAppMode),
    ] {
        window.set_theme(theme)?;
        assert_eq!(preferred(&window), expected, "{theme:?} へ切り替えたとき");
    }
    window.close();

    // はじめから Light のアプリで作ったウィンドウも、最初から従う。
    ui.set_theme(Theme::Light)?;
    let created = ui.window("はじめから", 320.0, 240.0)?;
    let theme = preferred(&created);
    ui.set_theme(Theme::System)?;
    created.close();
    assert_eq!(theme, TitleBarTheme::Light);
    Ok(())
}

/// `size` and `on_resize` are the size of the content row, excluding the title bar
/// band naui draws and the menu bar (the same as macOS's `contentView` and the area
/// below GTK's header bar). `Window.Bounds` includes what is behind the title bar,
/// so as is it differs.
///
/// Messages are pumped until the row has an actual size. In environments where it
/// never gets one (CI), it passes without checking.
/// The app's language is set on the window's content, which every element inside
/// inherits (`FrameworkElement.Language`).
fn app_language_is_set_on_the_window_content(ui: &Ui) -> Result<()> {
    naui_core::set_app_language(Some("ja-JP"));
    let window = ui.window("言語", 200.0, 120.0)?;
    let stack = ui.stack(Orientation::Vertical)?;
    let label = ui.label("今日は")?;
    stack.append(&label);
    window.set_child(&stack);
    naui_core::set_app_language(None);
    let root = window
        .native_window()
        .Content()
        .expect("ウィンドウの中身")
        .cast::<FrameworkElement>()
        .expect("根は FrameworkElement");
    assert_eq!(root.Language().expect("Language").to_string(), "ja-JP");
    assert_eq!(
        native::<FrameworkElement>(&label)
            .Language()
            .expect("Language")
            .to_string(),
        "ja-JP",
        "中の要素は根の言語を継ぐこと"
    );
    window.close();
    Ok(())
}

/// A right-to-left layout is `FlowDirection` on the window's content, which every
/// element inside inherits. XAML mirrors by a transform on the rendering, so the
/// elements that draw for themselves (`Canvas`, `Image`, `Video`) and `NumberInput`
/// are given `LeftToRight` back.
fn right_to_left_layout_is_set_on_the_window_content(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::FlowDirection;

    naui_core::set_app_layout_direction(Some(LayoutDirection::Rtl));
    let built = (|| -> Result<_> {
        let window = ui.window("書字方向", 520.0, 200.0)?;
        let stack = ui.stack(Orientation::Vertical)?;
        let row = ui.stack(Orientation::Horizontal)?;
        let first = ui.button("一")?;
        let second = ui.button("二")?;
        row.append(&first);
        row.append(&second);
        stack.append(&row);
        let group = ui.group("")?;
        let content = ui.label("中身")?;
        content.set_sizing(Sizing::fill_width());
        group.set_child(&content);
        group.set_padding(naui_core::Padding {
            top: 2.0,
            bottom: 2.0,
            start: 4.0,
            end: 20.0,
        });
        stack.append(&group);
        let number = ui.number_input(-5.0)?;
        let canvas = ui.canvas()?;
        let image = ui.image("")?;
        let video = ui.video("")?;
        stack.append(&number);
        stack.append(&canvas);
        stack.append(&image);
        stack.append(&video);
        window.set_child(&stack);
        let toolbar = ui.toolbar()?;
        toolbar.set_items(&[naui_core::ToolbarItem::new(ToolbarIcon::Open, "開く")]);
        window.set_toolbar(&toolbar);
        Ok((
            window, first, second, group, content, number, canvas, image, video, toolbar,
        ))
    })();
    assert_eq!(ui.layout_direction(), LayoutDirection::Rtl);
    naui_core::set_app_layout_direction(None);
    let (window, first, second, group, content, number, canvas, image, video, toolbar) = built?;

    let root = window
        .native_window()
        .Content()
        .expect("ウィンドウの中身")
        .cast::<FrameworkElement>()
        .expect("根は FrameworkElement");
    let direction = |element: &FrameworkElement| element.FlowDirection().expect("FlowDirection");
    assert_eq!(direction(&root), FlowDirection::RightToLeft);
    assert_eq!(
        direction(&native::<FrameworkElement>(&first)),
        FlowDirection::RightToLeft,
        "中の要素は根の向きを継ぐこと"
    );
    for (name, element) in [
        ("数値入力", native::<FrameworkElement>(&number)),
        ("描画面", native::<FrameworkElement>(&canvas)),
        ("画像", native::<FrameworkElement>(&image)),
        ("動画", native::<FrameworkElement>(&video)),
    ] {
        assert_eq!(
            direction(&element),
            FlowDirection::LeftToRight,
            "{name}は左から右のまま"
        );
    }

    // 横に並べた最初の子が右に来る (反転は描画の変換なので、窓から見た位置で比べる)。
    window.show();
    let first_element = native::<FrameworkElement>(&first);
    let laid_out = || first_element.ActualWidth().unwrap_or(0.0) > 0.0;
    pump_until(SCROLL_LAYOUT_TIMEOUT, laid_out);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !laid_out() {
            println!("     (実寸が付かない環境なので、位置は確かめずに通す)");
            return;
        }
        let x = |element: &FrameworkElement| {
            element
                .TransformToVisual(None)
                .and_then(|transform| {
                    transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
                })
                .expect("窓から見た位置")
                .X
        };
        let first_x = x(&first_element);
        let second_x = x(&native::<FrameworkElement>(&second));
        assert!(
            first_x > second_x,
            "最初の子が右に来ること: 一 {first_x} / 二 {second_x}"
        );

        // Group の余白の start は先頭側 (右) に付く。反転した要素の原点は右上に
        // なるので、両端を窓の座標へ移してから左右を決める。
        let edges = |element: &FrameworkElement| {
            let width = element.ActualWidth().unwrap_or(0.0) as f32;
            let transform = element.TransformToVisual(None).expect("窓への変換");
            let a = transform
                .TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
                .expect("端")
                .X;
            let b = transform
                .TransformPoint(windows::Foundation::Point { X: width, Y: 0.0 })
                .expect("端")
                .X;
            (a.min(b), a.max(b))
        };
        let (outer_left, outer_right) = edges(&native::<FrameworkElement>(&group));
        let (inner_left, inner_right) = edges(&native::<FrameworkElement>(&content));
        let (left_gap, right_gap) = (inner_left - outer_left, outer_right - inner_right);
        assert!(
            left_gap - right_gap > 10.0,
            "end の 20 が左、start の 4 が右: 左 {left_gap} / 右 {right_gap}"
        );

        // タイトルバーの中身は鏡映しになるが、システムが描くキャプション
        // ボタン (46 幅 × 3) は右端に残る。タイトル文字はその左に収まり、
        // ツールバーはさらにその左 (先頭から見て後ろ) に来る。
        let title_bar = root
            .cast::<Grid>()
            .expect("根は Grid")
            .Children()
            .and_then(|children| children.GetAt(0))
            .expect("タイトルバー")
            .cast::<Grid>()
            .expect("タイトルバーは Grid");
        let title = title_bar
            .Children()
            .and_then(|children| children.GetAt(0))
            .expect("タイトル文字")
            .cast::<FrameworkElement>()
            .expect("タイトル文字は FrameworkElement");
        let (_, root_right) = edges(&root);
        let (title_left, title_right) = edges(&title);
        assert!(
            title_right <= root_right - 138.0,
            "タイトル文字がキャプションボタンに重ならないこと: 文字の右端 {title_right} / 窓の右端 {root_right}"
        );
        let bar = toolbar
            .native_command_bar()
            .cast::<FrameworkElement>()
            .expect("CommandBar");
        let (_, bar_right) = edges(&bar);
        assert!(
            bar_right <= title_left,
            "ツールバーはタイトル文字の左: ツールバーの右端 {bar_right} / 文字の左端 {title_left}"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

fn window_size_is_the_content_row(ui: &Ui) -> Result<()> {
    let window = ui.window("大きさ", 420.0, 300.0)?;
    let reported = Rc::new(Cell::new(None));
    window.on_resize({
        let reported = reported.clone();
        move |size| reported.set(Some(size))
    });
    let stack = ui.stack(Orientation::Vertical)?;
    stack.append(&ui.label("中身")?);
    window.set_child(&stack);
    let menu_bar = ui.menu_bar()?;
    menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規"])]);
    window.set_menu_bar(&menu_bar);
    window.show();
    let content_row = window
        .native_window()
        .Content()
        .expect("ウィンドウの中身")
        .cast::<Grid>()
        .expect("根は Grid")
        .Children()
        .expect("根の子")
        .GetAt(2)
        .expect("中身の行")
        .cast::<FrameworkElement>()
        .expect("行は FrameworkElement");
    let measure = || {
        (
            content_row.ActualWidth().unwrap_or(0.0),
            content_row.ActualHeight().unwrap_or(0.0),
        )
    };
    // メニューバーが並んで中身の行が縮み、その通知が届くまで待つ。
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        measure().1 > 0.0 && reported.get() == Some(window.size())
    });

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let row = measure();
        if row.1 <= 0.0 {
            println!("     (中身の行に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let size = window.size();
        let near =
            |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
        assert!(
            near(size, row),
            "size {size:?} が中身の行 {row:?} と同じこと"
        );
        let bounds = window.native_window().Bounds().expect("Bounds");
        assert!(
            f64::from(bounds.Height) - size.1 > 32.0,
            "タイトルバーとメニューバーの分だけ Bounds より低いこと"
        );
        let last = reported.get().expect("on_resize が呼ばれていること");
        assert!(
            near(last, size),
            "最後の通知 {last:?} が size {size:?} と同じこと"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A switch and radio buttons with short labels do not take WinUI's default minimum
/// width (`ToggleSwitch` 154 / `RadioButton` 120).
///
/// With the minimum left in place, the control after a switch, and the items of a
/// horizontal radio group, end up far apart. naui removes it with an implicit style
/// based on Fluent's default style, the same as for `CheckBox`. Without the base, the
/// switch falls back to a template that keeps 154 even with `MinWidth` = 0, so the
/// laid-out width is checked rather than the property. Horizontal radio items are
/// separated by WinUI's `RadioButtonsColumnSpacing` (7).
///
/// The style is applied once the controls are in a shown window, so messages are
/// pumped until they are laid out. In environments where they never load (CI), it
/// passes without checking.
fn short_labels_drop_the_minimum_width(ui: &Ui) -> Result<()> {
    let window = ui.window("最小幅", 420.0, 200.0)?;
    let stack = ui.stack(Orientation::Vertical)?;
    let toggle = ui.toggle("On")?;
    let radio = ui.radio_group()?;
    radio.set_items(&["A", "B"]);
    radio.set_orientation(Orientation::Horizontal);
    stack.append(&toggle);
    stack.append(&radio);
    window.set_child(&stack);
    window.show();

    let switch = native::<ToggleSwitch>(&toggle);
    let buttons: Vec<FrameworkElement> = {
        let panel = native::<StackPanel>(&radio)
            .Children()
            .expect("ラジオグループの子");
        (0..panel.Size().unwrap_or(0))
            .map(|index| {
                panel
                    .GetAt(index)
                    .expect("ラジオボタン")
                    .cast::<FrameworkElement>()
                    .expect("ラジオボタンは FrameworkElement")
            })
            .collect()
    };
    let laid_out = |element: &FrameworkElement| {
        element.IsLoaded().unwrap_or(false) && element.ActualWidth().unwrap_or(0.0) > 0.0
    };
    let switch_element: FrameworkElement = switch.cast().expect("ToggleSwitch は FrameworkElement");
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        laid_out(&switch_element) && buttons.iter().all(laid_out)
    });

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !laid_out(&switch_element) {
            println!("     (コントロールが読み込まれない環境なので、確かめずに通す)");
            return;
        }
        assert_eq!(buttons.len(), 2, "項目の数だけラジオボタンがあること");
        // MinWidth の値でなく、実際に占める幅で確かめる。Fluent の既定スタイル
        // を引き継げていないと、MinWidth が 0 でもテンプレートが 154 を取る。
        let switch_width = switch.ActualWidth().unwrap_or(f64::NAN);
        assert!(
            switch_width > 0.0 && switch_width < 154.0,
            "ToggleSwitch が既定の最小幅 154 より狭いこと: {switch_width}"
        );
        for button in &buttons {
            let width = button.ActualWidth().unwrap_or(f64::NAN);
            assert!(
                width > 0.0 && width < 120.0,
                "RadioButton が既定の最小幅 120 より狭いこと: {width}"
            );
        }
        // 横に並べた項目の間は、WinUI の RadioButtons と同じ 7 だけ空く。
        let left = |element: &FrameworkElement| {
            element
                .cast::<UIElement>()
                .and_then(|element| element.ActualOffset())
                .map(|offset| f64::from(offset.X))
                .unwrap_or(f64::NAN)
        };
        let first_end = left(&buttons[0]) + buttons[0].ActualWidth().unwrap_or(f64::NAN);
        let gap = left(&buttons[1]) - first_end;
        assert!(
            (gap - 7.0).abs() < 0.5,
            "横に並べたラジオの項目の間が 7 空くこと: {gap}"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

fn fixed_box(ui: &Ui, width: f64, height: f64) -> Result<naui_windows::Stack> {
    let child = ui.stack(Orientation::Vertical)?;
    child.set_sizing(Sizing::fixed(width, height));
    Ok(child)
}

/// Children go on a line while they fit and wrap onto the next one otherwise. The
/// panel's height is the height of the lines at its width, decided in WinUI's own
/// layout pass (`MeasureOverride` / `ArrangeOverride`). A `Fill` child takes the
/// room left in its line and stretches to the line's height; the alignment places a
/// line without one.
fn flow_wraps_onto_new_lines(ui: &Ui) -> Result<()> {
    let window = ui.window("折り返し", 600.0, 400.0)?;
    let root = ui.stack(Orientation::Vertical)?;
    root.set_sizing(Sizing::fill());
    root.set_align(Align::Start);
    let flow = ui.flow()?;
    flow.set_spacing(10.0, 5.0);
    flow.set_sizing(Sizing::fixed(250.0, 0.0).height(naui_core::Length::Auto));
    let boxes: Vec<naui_windows::Stack> = (0..3)
        .map(|_| fixed_box(ui, 100.0, 20.0))
        .collect::<Result<_>>()?;
    for child in &boxes {
        flow.append(child);
    }
    root.append(&flow);
    window.set_child(&root);
    window.show();

    let panel = native::<FrameworkElement>(&flow);
    let laid_out = || panel.ActualHeight().unwrap_or(0.0) > 0.0;
    pump_until(SCROLL_LAYOUT_TIMEOUT, laid_out);
    let position = |widget: &dyn Widget| -> (f64, f64, f64, f64) {
        let element = native::<FrameworkElement>(widget);
        let origin = element
            .TransformToVisual(&panel)
            .and_then(|transform| {
                transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
            })
            .expect("Flow から見た位置");
        (
            f64::from(origin.X).round(),
            f64::from(origin.Y).round(),
            element.ActualWidth().unwrap_or(f64::NAN).round(),
            element.ActualHeight().unwrap_or(f64::NAN).round(),
        )
    };
    let settle = |expected_height: f64| {
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (panel.ActualHeight().unwrap_or(0.0) - expected_height).abs() < 0.5
        });
    };

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !laid_out() {
            println!("     (実寸が付かない環境なので、大きさと位置は確かめずに通す)");
            return;
        }
        assert_eq!(panel.ActualHeight().unwrap_or(f64::NAN), 45.0, "2 行");
        assert_eq!(position(&boxes[0]), (0.0, 0.0, 100.0, 20.0));
        assert_eq!(position(&boxes[1]), (110.0, 0.0, 100.0, 20.0));
        assert_eq!(position(&boxes[2]), (0.0, 25.0, 100.0, 20.0));

        // 幅が変われば行も変わる。
        flow.set_sizing(Sizing::fixed(400.0, 0.0).height(naui_core::Length::Auto));
        settle(20.0);
        assert_eq!(panel.ActualHeight().unwrap_or(f64::NAN), 20.0, "1 行");
        assert_eq!(position(&boxes[2]), (220.0, 0.0, 100.0, 20.0));

        // 揃えは行の残りに置く。Fill の幅の子があればその子が受け取る。
        flow.set_align(Align::End);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || position(&boxes[0]).0 > 0.0);
        assert_eq!(position(&boxes[0]).0, 80.0, "右寄せ");
        boxes[1].set_sizing(
            Sizing::fixed(0.0, 0.0)
                .width(naui_core::Length::Fill)
                .height(naui_core::Length::Fill),
        );
        pump_until(SCROLL_LAYOUT_TIMEOUT, || position(&boxes[0]).0 < 0.5);
        assert_eq!(
            position(&boxes[0]).0,
            0.0,
            "Fill の子があれば揃えは効かない"
        );
        assert_eq!(
            position(&boxes[1]),
            (110.0, 0.0, 180.0, 20.0),
            "Fill の子が行の残りと行の高さを受け取る"
        );

        // 隠した子は場所も間隔も取らない。
        flow.set_align(Align::Start);
        boxes[1].set_visible(false);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || position(&boxes[2]).0 < 111.0);
        assert_eq!(position(&boxes[2]).0, 110.0);
    }));

    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A child wider than the flow (without `Fill`) keeps its width and is cut off,
/// but the flow still lays out its other lines in its own width. The flow asks for
/// the wider child's width, so WinUI arranges it at that width (and clips it to its
/// slot); the alignment and the `Fill` children must not use that width, or they
/// end up beyond the visible part.
fn flow_lays_out_other_lines_in_its_width_beside_a_wider_child(ui: &Ui) -> Result<()> {
    let window = ui.window("広い子", 600.0, 400.0)?;
    let root = ui.stack(Orientation::Vertical)?;
    root.set_sizing(Sizing::fill());
    root.set_align(Align::Start);
    let flow = ui.flow()?;
    flow.set_spacing(10.0, 5.0);
    flow.set_align(Align::End);
    flow.set_sizing(Sizing::fixed(250.0, 0.0).height(naui_core::Length::Auto));
    let wide = fixed_box(ui, 400.0, 20.0)?;
    let first = fixed_box(ui, 100.0, 20.0)?;
    let second = fixed_box(ui, 100.0, 20.0)?;
    flow.append(&wide);
    flow.append(&first);
    flow.append(&second);
    root.append(&flow);
    window.set_child(&root);
    window.show();

    let panel = native::<FrameworkElement>(&flow);
    let laid_out = || panel.ActualHeight().unwrap_or(0.0) > 0.0;
    pump_until(SCROLL_LAYOUT_TIMEOUT, laid_out);
    let position = |widget: &dyn Widget| -> (f64, f64, f64) {
        let element = native::<FrameworkElement>(widget);
        let origin = element
            .TransformToVisual(&panel)
            .and_then(|transform| {
                transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
            })
            .expect("Flow から見た位置");
        (
            f64::from(origin.X).round(),
            f64::from(origin.Y).round(),
            element.ActualWidth().unwrap_or(f64::NAN).round(),
        )
    };

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !laid_out() {
            println!("     (実寸が付かない環境なので、大きさと位置は確かめずに通す)");
            return;
        }
        assert_eq!(panel.ActualHeight().unwrap_or(f64::NAN), 45.0, "2 行");
        assert_eq!(position(&wide), (0.0, 0.0, 400.0), "広い子は縮めない");
        // 2 行目 (100 + 10 + 100) は 250 の幅の右端へ寄せる。
        assert_eq!(position(&first), (40.0, 25.0, 100.0), "揃えは Flow の幅で");
        assert_eq!(position(&second), (150.0, 25.0, 100.0));

        // Fill の子は Flow の幅の残りを受け取る。
        second.set_sizing(Sizing::fixed(0.0, 20.0).width(naui_core::Length::Fill));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || position(&first).0 < 0.5);
        assert_eq!(position(&first), (0.0, 25.0, 100.0));
        assert_eq!(
            position(&second),
            (110.0, 25.0, 140.0),
            "Fill の子は Flow の幅までを受け取る"
        );
    }));

    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Giving an `Auto` label `Fill` on the width (or taking it away) changes no
/// property WinUI lays out by (a `TextBlock` is already `Stretch`): only naui's own
/// record, which the flow reads while measuring. `apply_sizing` asks the parent to
/// measure again, so the flow hands the label the rest of its line (and takes it
/// back). A `TextBlock`'s `ActualWidth` is the width of its text, so the arranged
/// width is read from `RenderSize`.
fn flow_follows_a_child_that_only_changes_its_fill(ui: &Ui) -> Result<()> {
    let window = ui.window("Fill だけ", 600.0, 400.0)?;
    let root = ui.stack(Orientation::Vertical)?;
    root.set_sizing(Sizing::fill());
    root.set_align(Align::Start);
    let flow = ui.flow()?;
    flow.set_spacing(10.0, 5.0);
    flow.set_sizing(Sizing::fixed(250.0, 0.0).height(naui_core::Length::Auto));
    let first = fixed_box(ui, 100.0, 20.0)?;
    let label = ui.label("あ")?;
    flow.append(&first);
    flow.append(&label);
    root.append(&flow);
    window.set_child(&root);
    window.show();

    let panel = native::<FrameworkElement>(&flow);
    let laid_out = || panel.ActualHeight().unwrap_or(0.0) > 0.0;
    pump_until(SCROLL_LAYOUT_TIMEOUT, laid_out);
    let text = native::<UIElement>(&label);
    let width = || {
        text.RenderSize()
            .map(|size| f64::from(size.Width))
            .unwrap_or(f64::NAN)
            .round()
    };

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !laid_out() {
            println!("     (実寸が付かない環境なので、大きさと位置は確かめずに通す)");
            return;
        }
        let natural = width();
        assert!(natural > 0.0 && natural < 100.0, "自然な幅: {natural}");
        label.set_sizing(Sizing::fill_width());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || width() > 139.0);
        assert_eq!(width(), 140.0, "Fill を付けたら行の残りを受け取る");
        label.set_sizing(Sizing::new());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || width() < 100.0);
        assert_eq!(width(), natural, "Fill を外したら自然な幅へ戻る");
    }));

    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

fn flow_inserts_and_removes_children(ui: &Ui) -> Result<()> {
    let flow = ui.flow()?;
    let first = ui.label("一")?;
    let second = ui.label("二")?;
    let third = ui.label("三")?;
    flow.append(&first);
    flow.append(&third);
    flow.insert(1, &second);
    assert_eq!(flow.len(), 3);
    let panel = native::<naui_winui3::Microsoft::UI::Xaml::Controls::Panel>(&flow);
    let texts = || -> Vec<String> {
        let children = panel.Children().expect("Children");
        (0..children.Size().unwrap_or(0))
            .filter_map(|index| children.GetAt(index).ok())
            .filter_map(|child| child.cast::<TextBlock>().ok())
            .map(|text| text.Text().unwrap_or_default().to_string())
            .collect()
    };
    assert_eq!(texts(), ["一", "二", "三"]);
    // ほかの入れ物 (これ自身も) にいる子は断る。
    flow.append(&first);
    let stack = ui.stack(Orientation::Vertical)?;
    stack.append(&first);
    assert_eq!((flow.len(), stack.len()), (3, 0));
    flow.remove(0);
    assert_eq!(texts(), ["二", "三"]);
    flow.remove(5);
    assert_eq!(flow.len(), 2);
    flow.clear();
    assert!(flow.is_empty());
    assert!(texts().is_empty());
    // 外した子はほかへ入れられる。
    stack.append(&first);
    stack.append(&second);
    assert_eq!(stack.len(), 2);
    Ok(())
}

/// A `Fill` child with a maximum grows up to it and then sits where an `Auto` child
/// would: at the start of the cell horizontally, in the middle vertically. This is
/// how GTK, macOS and the Web place it. WinUI alone would center a `Stretch` element
/// stopped by `MaxWidth`, so naui puts it into a one-column Grid.
///
/// Removing it from the cell also takes it out of that Grid, so it can be placed
/// again. Messages are pumped until it is laid out; in environments where it never
/// is (CI), the sizes and positions pass without checking.
fn grid_places_a_capped_fill_child_like_an_auto_one(ui: &Ui) -> Result<()> {
    let window = ui.window("上限付きの Fill", 600.0, 400.0)?;
    let grid = ui.grid()?;
    grid.set_column_track(0, naui_core::Track::FILL);
    grid.set_row_track(0, naui_core::Track::FILL);
    grid.set_sizing(Sizing::fill());
    let capped = ui.stack(Orientation::Vertical)?;
    capped.set_sizing(Sizing::fill().max_width(200.0).max_height(100.0));
    let cell = GridCell::new(0, 0);
    grid.attach(&capped, cell);
    window.set_child(&grid);
    window.show();

    let child = native::<FrameworkElement>(&capped);
    let root = native::<Grid>(&grid);
    let laid_out = || child.ActualWidth().unwrap_or(0.0) > 0.0;
    pump_until(SCROLL_LAYOUT_TIMEOUT, laid_out);

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !laid_out() {
            println!("     (実寸が付かない環境なので、大きさと位置は確かめずに通す)");
            return;
        }
        let size = (
            child.ActualWidth().unwrap_or(f64::NAN),
            child.ActualHeight().unwrap_or(f64::NAN),
        );
        assert_eq!(size, (200.0, 100.0), "上限まで広がる");
        let origin = child
            .TransformToVisual(&root)
            .and_then(|transform| {
                transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
            })
            .expect("グリッドから見た位置");
        assert!(
            f64::from(origin.X).abs() < 0.5,
            "横はマスの先頭: {origin:?}"
        );
        // The cell's height can be odd, and layout rounding then moves the middle to a
        // whole pixel (149.5 becomes 150), so allow up to one pixel.
        let middle = (root.ActualHeight().unwrap_or(f64::NAN) - 100.0) / 2.0;
        assert!(
            (f64::from(origin.Y) - middle).abs() <= 1.0,
            "縦はマスの中央 ({middle}): {origin:?}"
        );
    }));

    grid.remove(cell);
    // 包みから出ていれば、ほかのパネルへそのまま足せる。
    let element = native::<UIElement>(&capped);
    let released = StackPanel::new()
        .and_then(|panel| panel.Children())
        .map(|children| {
            let appended = children.Append(&element).is_ok();
            let _ = children.Clear();
            appended
        })
        .unwrap_or(false);
    let other = ui.grid()?;
    other.attach(&capped, cell);
    // ウィンドウに載っていないグリッドの中では Parent が null を返すので、
    // 包みの Grid の中身を直接見る。
    let identity = |element: &UIElement| element.cast::<windows_core::IUnknown>().ok();
    let placed_again = other.len() == 1
        && native::<Grid>(&other)
            .Children()
            .and_then(|children| children.GetAt(0))
            .and_then(|wrapper| wrapper.cast::<Grid>())
            .and_then(|wrapper| wrapper.Children())
            .and_then(|children| children.GetAt(0))
            .is_ok_and(|inner| identity(&inner) == identity(&element));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    assert!(released, "外すと包みからも出る");
    assert!(placed_again, "外したあとは別のグリッドへ置ける");
    Ok(())
}

/// `set_sizing` after the child is placed in a Grid replaces the maximum width it
/// was placed with: a new maximum, no maximum, and a maximum given to a child placed
/// without one.
///
/// Whether the child is wrapped is checked everywhere. Messages are pumped until it
/// is laid out; in environments where it never is (CI), the widths and positions
/// pass without checking.
fn grid_follows_a_changed_maximum_width(ui: &Ui) -> Result<()> {
    let window = ui.window("上限の変更", 600.0, 400.0)?;
    let grid = ui.grid()?;
    grid.set_column_track(0, naui_core::Track::FILL);
    grid.set_row_track(0, naui_core::Track::FILL);
    grid.set_sizing(Sizing::fill());
    let capped = ui.stack(Orientation::Vertical)?;
    capped.set_sizing(Sizing::fill().max_width(200.0));
    grid.attach(&capped, GridCell::new(0, 0));
    window.set_child(&grid);
    window.show();

    let child = native::<FrameworkElement>(&capped);
    let element = native::<UIElement>(&capped);
    let root = native::<Grid>(&grid);
    let identity = |element: &UIElement| element.cast::<windows_core::IUnknown>().ok();
    let wrapped = || {
        root.Children()
            .and_then(|children| children.GetAt(0))
            .is_ok_and(|placed| identity(&placed) != identity(&element))
    };
    let width = || child.ActualWidth().unwrap_or(0.0);
    let left = || {
        child
            .TransformToVisual(&root)
            .and_then(|transform| {
                transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
            })
            .map(|origin| f64::from(origin.X))
            .unwrap_or(f64::NAN)
    };
    pump_until(SCROLL_LAYOUT_TIMEOUT, || width() > 0.0);
    let laid_out = width() > 0.0;

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !laid_out {
            println!("     (実寸が付かない環境なので、幅と位置は確かめずに通す)");
        }
        assert!(wrapped(), "上限付きで置くと包まれる");

        capped.set_sizing(Sizing::fill().max_width(400.0));
        assert!(wrapped(), "上限を変えても包まれたまま");
        if laid_out {
            pump_until(SCROLL_LAYOUT_TIMEOUT, || width() == 400.0);
            assert_eq!(width(), 400.0, "新しい上限まで広がる");
            assert!(left().abs() < 0.5, "横はマスの先頭: {}", left());
        }

        capped.set_sizing(Sizing::fill());
        assert!(!wrapped(), "上限を外すと包みから出る");
        if laid_out {
            let cell = root.ActualWidth().unwrap_or(f64::NAN);
            pump_until(SCROLL_LAYOUT_TIMEOUT, || width() == cell);
            assert_eq!(width(), cell, "上限を外すとマスいっぱいに広がる");
        }

        capped.set_sizing(Sizing::fill().max_width(150.0));
        assert!(wrapped(), "置いたあとで上限を付けると包まれる");
        if laid_out {
            pump_until(SCROLL_LAYOUT_TIMEOUT, || width() == 150.0);
            assert_eq!(width(), 150.0, "付けた上限まで広がる");
            assert!(left().abs() < 0.5, "横はマスの先頭: {}", left());
        }
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The width and height given to `ui.window` and `set_size` are the same content size
/// as the `size` of [`window_size_is_the_content_row`] (excluding the title bar, menu
/// bar and frame). The outer frame is passed to `AppWindow.Resize`, so the outer
/// frame is larger by that much.
///
/// The menu bar's height is not known until it is laid out, so it is refitted once
/// after showing. Messages are pumped until the row has an actual size; in
/// environments where it never gets one (CI), it passes without checking.
fn window_set_size_is_the_content_size(ui: &Ui) -> Result<()> {
    let window = ui.window("大きさの指定", 900.0, 640.0)?;
    assert_eq!(
        window.size(),
        (900.0, 640.0),
        "表示の前は ui.window の大きさ"
    );
    let stack = ui.stack(Orientation::Vertical)?;
    stack.append(&ui.label("中身")?);
    window.set_child(&stack);
    let menu_bar = ui.menu_bar()?;
    menu_bar.set_menus(&[MenuSpec::new("ファイル", ["新規"])]);
    window.set_menu_bar(&menu_bar);
    window.show();
    let content_row = window
        .native_window()
        .Content()
        .expect("ウィンドウの中身")
        .cast::<Grid>()
        .expect("根は Grid")
        .Children()
        .expect("根の子")
        .GetAt(2)
        .expect("中身の行")
        .cast::<FrameworkElement>()
        .expect("行は FrameworkElement");
    let measure = || {
        (
            content_row.ActualWidth().unwrap_or(0.0),
            content_row.ActualHeight().unwrap_or(0.0),
        )
    };
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
    pump_until(SCROLL_LAYOUT_TIMEOUT, || near(measure(), (900.0, 640.0)));

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if measure().1 <= 0.0 {
            println!("     (中身の行に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        assert!(
            near(window.size(), (900.0, 640.0)),
            "表示した中身 {:?} が ui.window の 900×640 であること",
            window.size()
        );
        let scale = content_row
            .XamlRoot()
            .and_then(|root| root.RasterizationScale())
            .expect("RasterizationScale");
        let outer = window
            .native_window()
            .AppWindow()
            .and_then(|app_window| app_window.Size())
            .expect("AppWindow.Size");
        assert!(
            f64::from(outer.Width) > 900.0 * scale
                && f64::from(outer.Height) - 640.0 * scale > 32.0,
            "外枠 {}×{} が中身より枠・タイトルバー・メニューバーの分だけ大きいこと",
            outer.Width,
            outer.Height
        );

        // 表示した後に変えても、中身の大きさになる。
        window.set_size(500.0, 400.0);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || near(measure(), (500.0, 400.0)));
        assert!(
            near(window.size(), (500.0, 400.0)),
            "set_size 後の中身 {:?} が 500×400 であること",
            window.size()
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The position is the outer frame's top left counted right and down from the
/// primary screen's top left (DIP). `AppWindow.Position` is in physical pixels, so it
/// is the value multiplied by `RasterizationScale`.
fn window_position_round_trips(ui: &Ui) -> Result<()> {
    let near = |a: Option<(f64, f64)>, b: (f64, f64)| {
        a.is_some_and(|a| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0)
    };
    let window = ui.window("位置", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    window.set_position(120.0, 140.0);
    assert!(
        near(window.position(), (120.0, 140.0)),
        "表示の前: {:?}",
        window.position()
    );
    window.show();
    pump_until(Duration::from_millis(300), || false);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        assert!(
            near(window.position(), (120.0, 140.0)),
            "表示の後: {:?}",
            window.position()
        );
        window.set_position(200.0, 160.0);
        assert!(
            near(window.position(), (200.0, 160.0)),
            "表示中に動かす: {:?}",
            window.position()
        );
        let native = window
            .native_window()
            .AppWindow()
            .and_then(|app_window| app_window.Position())
            .expect("AppWindow.Position");
        let (x, _) = window.position().expect("位置");
        assert!(
            f64::from(native.X) >= x - 1.0,
            "物理ピクセルは DIP 以上: {} / {x}",
            native.X
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Maximize and minimize (`OverlappedPresenter`) and fullscreen
/// (`FullScreenPresenter`) round-trip with `state`, and `on_state_change` is called
/// on each change.
///
/// In sessions without a screen, maximizing may not work, in which case it passes
/// without checking (the same as the other window cases).
fn window_state_round_trips(ui: &Ui) -> Result<()> {
    let window = ui.window("状態", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    let seen = Rc::new(RefCell::new(Vec::new()));
    window.on_state_change({
        let seen = seen.clone();
        move |state| seen.borrow_mut().push(state)
    });
    window.show();
    pump_until(Duration::from_millis(300), || false);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        assert_eq!(window.state(), WindowState::Normal);
        let steps = [
            WindowState::Maximized,
            WindowState::Normal,
            WindowState::Minimized,
            WindowState::Normal,
            WindowState::Fullscreen,
            // 全画面から出るときは、最初の OverlappedPresenter を付け直す。
            WindowState::Maximized,
            WindowState::Normal,
        ];
        for (index, step) in steps.into_iter().enumerate() {
            window.set_state(step);
            pump_until(SCROLL_LAYOUT_TIMEOUT, || window.state() == step);
            if index == 0 && window.state() != step {
                println!("     (最大化が効かない環境なので、確かめずに通す)");
                return;
            }
            assert_eq!(window.state(), step, "{index} 番目");
        }
        // 全画面から出るときは、OverlappedPresenter を付け直したところで
        // いったん Normal が届くことがある。
        let seen = seen.borrow();
        assert_eq!(seen.first(), Some(&WindowState::Maximized), "{seen:?}");
        assert_eq!(seen.last(), Some(&WindowState::Normal), "{seen:?}");
        for state in [WindowState::Minimized, WindowState::Fullscreen] {
            assert!(seen.contains(&state), "{state:?} も届く: {seen:?}");
        }
        assert!(
            seen.windows(2).all(|pair| pair[0] != pair[1]),
            "同じ状態を続けて知らせない: {seen:?}"
        );
        let presenter = window
            .native_window()
            .AppWindow()
            .and_then(|app_window| app_window.Presenter())
            .and_then(|presenter| presenter.Kind())
            .expect("Presenter.Kind");
        assert_eq!(
            presenter,
            naui_winui3::Microsoft::UI::Windowing::AppWindowPresenterKind::Overlapped
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// While maximized, minimized or in fullscreen, `position` returns the position for
/// returning to normal, and `set_position` decides that position without changing
/// the state or the visible frame.
fn window_position_while_not_normal(ui: &Ui) -> Result<()> {
    let near = |a: Option<(f64, f64)>, b: (f64, f64)| {
        a.is_some_and(|a| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0)
    };
    let window = ui.window("状態の間の位置", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    window.set_position(120.0, 140.0);
    window.show();
    pump_until(Duration::from_millis(300), || false);
    let native_position = || {
        window
            .native_window()
            .AppWindow()
            .and_then(|app_window| app_window.Position())
            .map(|position| (position.X, position.Y))
            .expect("AppWindow.Position")
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let mut normal = (120.0, 140.0);
        for (index, state) in [
            WindowState::Maximized,
            WindowState::Minimized,
            WindowState::Fullscreen,
        ]
        .into_iter()
        .enumerate()
        {
            window.set_state(state);
            pump_until(SCROLL_LAYOUT_TIMEOUT, || window.state() == state);
            if index == 0 && window.state() != state {
                println!("     (最大化が効かない環境なので、確かめずに通す)");
                return;
            }
            assert_eq!(window.state(), state);
            assert!(
                near(window.position(), normal),
                "{state:?} の間は元の位置: {:?}",
                window.position()
            );
            let shown = native_position();
            normal = (200.0 + 20.0 * index as f64, 160.0 + 10.0 * index as f64);
            window.set_position(normal.0, normal.1);
            pump_until(Duration::from_millis(200), || false);
            assert_eq!(window.state(), state, "{state:?} のまま");
            assert_eq!(native_position(), shown, "{state:?} の枠は動かない");
            assert!(
                near(window.position(), normal),
                "{state:?} の間に決めた位置: {:?}",
                window.position()
            );
            window.set_state(WindowState::Normal);
            pump_until(SCROLL_LAYOUT_TIMEOUT, || {
                window.state() == WindowState::Normal
            });
            assert_eq!(window.state(), WindowState::Normal);
            assert!(
                near(window.position(), normal),
                "{state:?} から戻ると決めた位置: {:?}",
                window.position()
            );
        }
        // 全画面の間に決めた位置は、全画面から最大化へ移っても元に戻す先になる。
        window.set_state(WindowState::Fullscreen);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            window.state() == WindowState::Fullscreen
        });
        window.set_position(260.0, 190.0);
        window.set_state(WindowState::Maximized);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            window.state() == WindowState::Maximized
        });
        assert_eq!(window.state(), WindowState::Maximized);
        assert!(
            near(window.position(), (260.0, 190.0)),
            "全画面から最大化: {:?}",
            window.position()
        );
        window.set_state(WindowState::Normal);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            window.state() == WindowState::Normal
        });
        assert!(
            near(window.position(), (260.0, 190.0)),
            "最大化から戻る: {:?}",
            window.position()
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// `placement` keeps the normal frame while maximized, minimized or in fullscreen,
/// and `set_size` there decides the size for returning without leaving the state.
fn window_placement_while_not_normal(ui: &Ui) -> Result<()> {
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
    let window = ui.window("保存する枠", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    window.set_position(120.0, 140.0);
    window.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        near(window.size(), (320.0, 200.0))
    });
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let placement = window.placement();
        assert!(near(placement.size, (320.0, 200.0)), "{placement:?}");
        assert!(
            placement
                .position
                .is_some_and(|position| near(position, (120.0, 140.0))),
            "{placement:?}"
        );
        assert_eq!(placement.state, WindowState::Normal);

        let mut normal = (320.0, 200.0);
        for (index, state) in [
            WindowState::Maximized,
            WindowState::Minimized,
            WindowState::Fullscreen,
        ]
        .into_iter()
        .enumerate()
        {
            window.set_state(state);
            pump_until(SCROLL_LAYOUT_TIMEOUT, || window.state() == state);
            if index == 0 && window.state() != state {
                println!("     (最大化が効かない環境なので、確かめずに通す)");
                return;
            }
            assert_eq!(window.state(), state);
            let placement = window.placement();
            assert!(
                near(placement.size, normal),
                "{state:?} の間は元の大きさ: {placement:?}"
            );
            normal = (360.0 + 20.0 * index as f64, 240.0 + 10.0 * index as f64);
            window.set_size(normal.0, normal.1);
            pump_until(Duration::from_millis(200), || false);
            assert_eq!(window.state(), state, "{state:?} のまま");
            assert!(
                near(window.placement().size, normal),
                "{state:?} の間に決めた大きさ: {:?}",
                window.placement()
            );
            window.set_state(WindowState::Normal);
            pump_until(SCROLL_LAYOUT_TIMEOUT, || {
                window.state() == WindowState::Normal && near(window.size(), normal)
            });
            assert_eq!(window.state(), WindowState::Normal);
            assert!(
                near(window.size(), normal),
                "{state:?} から戻ると決めた大きさ: {:?}",
                window.size()
            );
            assert!(
                window
                    .position()
                    .is_some_and(|position| near(position, (120.0, 140.0))),
                "{state:?} から戻っても位置は動かない: {:?}",
                window.position()
            );
        }

        // 最大化したまま最小化したら、戻す先の最大化を保存する。
        window.set_state(WindowState::Maximized);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            window.state() == WindowState::Maximized
        });
        window.set_state(WindowState::Minimized);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            window.state() == WindowState::Minimized
        });
        assert_eq!(window.state(), WindowState::Minimized);
        let placement = window.placement();
        assert_eq!(placement.state, WindowState::Maximized, "{placement:?}");
        assert!(near(placement.size, normal), "{placement:?}");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A placement read back from text and applied before showing puts the window in
/// that frame and state, and a position on no connected monitor is skipped.
fn window_placement_restores_before_show(ui: &Ui) -> Result<()> {
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
    let saved =
        WindowPlacement::parse("size=380x260 position=150,170 state=maximized").expect("読める");
    let window = ui.window("戻す枠", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    window.set_placement(&saved);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let before = window.placement();
        assert!(
            near(before.size, saved.size)
                && before
                    .position
                    .is_some_and(|position| near(position, (150.0, 170.0)))
                && before.state == WindowState::Maximized,
            "表示の前: {before:?}"
        );
        window.show();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            window.state() == WindowState::Maximized
        });
        if window.state() != WindowState::Maximized {
            println!("     (最大化が効かない環境なので、確かめずに通す)");
            return;
        }
        let placement = window.placement();
        assert!(near(placement.size, saved.size), "{placement:?}");
        window.set_state(WindowState::Normal);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            window.state() == WindowState::Normal && near(window.size(), saved.size)
        });
        assert!(near(window.size(), saved.size), "{:?}", window.size());
        assert!(
            window
                .position()
                .is_some_and(|position| near(position, (150.0, 170.0))),
            "{:?}",
            window.position()
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }

    // つながっていない画面の位置は使わない。
    let window = ui.window("外れた画面", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    let before = window.position();
    window.set_placement(&WindowPlacement {
        size: (320.0, 200.0),
        position: Some((-100_000.0, -100_000.0)),
        state: WindowState::Normal,
    });
    let after = window.position();
    window.close();
    assert_eq!(after, before);
    Ok(())
}

/// Without a child there is no content layer to wait for, so a size changed in the
/// normal state is still what `placement` reports once maximized.
fn window_placement_without_child(ui: &Ui) -> Result<()> {
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
    let window = ui.window("中身の無い枠", 320.0, 200.0)?;
    window.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        near(window.size(), (320.0, 200.0))
    });
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.set_size(640.0, 480.0);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            near(window.size(), (640.0, 480.0))
        });
        assert!(near(window.size(), (640.0, 480.0)), "{:?}", window.size());
        window.set_state(WindowState::Maximized);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            window.state() == WindowState::Maximized
        });
        if window.state() != WindowState::Maximized {
            println!("     (最大化が効かない環境なので、確かめずに通す)");
            return;
        }
        let placement = window.placement();
        assert!(near(placement.size, (640.0, 480.0)), "{placement:?}");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// `set_state` before showing is remembered and applied when shown.
fn window_state_requested_before_show(ui: &Ui) -> Result<()> {
    let window = ui.window("表示前の状態", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    window.set_state(WindowState::Maximized);
    assert_eq!(
        window.state(),
        WindowState::Maximized,
        "表示の前は頼んだ状態"
    );
    window.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        window.state() == WindowState::Maximized
    });
    let state = window.state();
    window.close();
    if state != WindowState::Maximized {
        println!("     (最大化が効かない環境なので、確かめずに通す)");
        return Ok(());
    }
    Ok(())
}

/// `set_resizable(false)` before showing still takes effect after showing.
///
/// Before the first show, `AppWindow.Presenter` may be empty, and even then the
/// requested value is not dropped but applied in `show`. Even if it is not empty in
/// this environment, that the value is kept across showing can still be checked.
fn window_resizable_requested_before_show(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Windowing::OverlappedPresenter;
    let window = ui.window("表示前の大きさの固定", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    window.set_resizable(false);
    assert!(!window.is_resizable(), "表示の前");
    window.show();
    pump_until(Duration::from_millis(300), || false);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        assert!(!window.is_resizable(), "表示の後");
        let presenter = window
            .native_window()
            .AppWindow()
            .and_then(|app_window| app_window.Presenter())
            .and_then(|presenter| presenter.cast::<OverlappedPresenter>())
            .expect("OverlappedPresenter");
        assert_eq!(presenter.IsResizable().ok(), Some(false));
        assert_eq!(presenter.IsMaximizable().ok(), Some(false));
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

fn window_resizable_round_trips(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Windowing::OverlappedPresenter;
    let window = ui.window("大きさの固定", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    let presenter = window
        .native_window()
        .AppWindow()
        .and_then(|app_window| app_window.Presenter())
        .and_then(|presenter| presenter.cast::<OverlappedPresenter>())
        .expect("OverlappedPresenter");
    assert!(window.is_resizable());
    window.set_resizable(false);
    assert!(!window.is_resizable());
    assert_eq!(presenter.IsResizable().ok(), Some(false));
    assert_eq!(
        presenter.IsMaximizable().ok(),
        Some(false),
        "最大化のボタンも消える"
    );
    window.set_resizable(true);
    assert!(window.is_resizable());
    assert_eq!(presenter.IsResizable().ok(), Some(true));
    assert_eq!(presenter.IsMaximizable().ok(), Some(true));
    window.close();
    Ok(())
}

/// `run` makes the process Per-Monitor V2.
///
/// The test executable has no DPI manifest, so unless naui chooses, it stays DPI
/// unaware (`DPI_AWARENESS_UNAWARE`), and on a screen at 125% or so the OS stretches
/// a screen drawn at 96 DPI and text is blurred. `RasterizationScale` and
/// `GetDpiForWindow` then always return 1.0 / 96.
///
/// It also checks that the window (HWND) is created with the same awareness and that
/// XAML's scale matches that window's DPI. Whether the scale is other than 1 depends
/// on the screen settings, so it is not assumed here.
fn windows_are_per_monitor_v2_dpi_aware(ui: &Ui) -> Result<()> {
    use windows::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, GetDpiForWindow, GetThreadDpiAwarenessContext,
        GetWindowDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    // SAFETY: どちらも UI スレッドの状態を読むだけ。
    let thread_is_v2 = unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    };
    assert!(
        thread_is_v2.as_bool(),
        "UI スレッドが Per-Monitor V2 であること"
    );

    let window = ui.window("表示倍率", 320.0, 240.0)?;
    let label = ui.label("倍率")?;
    window.set_child(&label);
    window.show();
    let native = window
        .native_window()
        .cast::<naui_winui3::IWindowNative>()
        .expect("IWindowNative");
    // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
    let hwnd = unsafe { native.WindowHandle() }.expect("HWND");
    let element = label.native_element().cast::<FrameworkElement>().ok();
    let scale = || {
        element
            .as_ref()
            .and_then(|element| element.XamlRoot().ok())
            .and_then(|root| root.RasterizationScale().ok())
    };
    pump_until(SCROLL_LAYOUT_TIMEOUT, || scale().is_some());

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: 上の HWND の状態を読むだけ。
        let window_is_v2 = unsafe {
            AreDpiAwarenessContextsEqual(
                GetWindowDpiAwarenessContext(hwnd),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
        };
        assert!(
            window_is_v2.as_bool(),
            "ウィンドウが Per-Monitor V2 で作られていること"
        );
        let Some(scale) = scale() else {
            println!("     (XamlRoot が付かない環境なので、倍率は確かめずに通す)");
            return;
        };
        // SAFETY: 上の HWND を渡すだけ。
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        println!("     (このウィンドウの DPI は {dpi}、倍率は {scale})");
        assert!(
            (scale - f64::from(dpi) / 96.0).abs() < 0.01,
            "RasterizationScale {scale} が GetDpiForWindow {dpi} / 96 と合うこと"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// `Settings::icon` is given to windows made after it, in the small and large sizes of
/// the window's scale. Windows without an app icon are sent none.
fn app_icon_goes_to_the_windows(ui: &Ui) -> Result<()> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, ICON_BIG, ICON_SMALL, WM_GETICON};

    let icons = |title: &str| -> Result<[isize; 2]> {
        let window = ui.window(title, 320.0, 240.0)?;
        let native = window
            .native_window()
            .cast::<naui_winui3::IWindowNative>()
            .expect("IWindowNative");
        // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから尋ねるだけ。
        let icons = unsafe {
            let hwnd = native.WindowHandle().expect("HWND");
            [ICON_SMALL, ICON_BIG].map(|kind| {
                SendMessageW(
                    hwnd,
                    WM_GETICON,
                    Some(WPARAM(kind as usize)),
                    Some(LPARAM(0)),
                )
                .0
            })
        };
        window.close();
        Ok(icons)
    };

    let before = icons("アイコンなし")?;
    let png = naui_core::media::encode_png(64, 64, &[200; 64 * 64 * 4])?;
    naui_windows::apply_icon_for_test(Some(naui_core::AppIcon::from_png(&png)?));
    let given = icons("アイコンあり")?;
    let again = icons("2 つ目の窓")?;
    naui_windows::apply_icon_for_test(None);

    assert!(given.iter().all(|icon| *icon != 0), "{given:?}");
    assert_ne!(given[0], given[1], "大きさごとに別のアイコン");
    assert_ne!(given, before, "既定のアイコンではない");
    assert_eq!(given, again, "どの窓も同じアイコンを使い回す");
    Ok(())
}

// -------------------------------------------------------------- メニューバー

/// The number of headings laid out in the `StackPanel`.
fn title_count(menu_bar: &naui_windows::MenuBar) -> u32 {
    menu_bar
        .native_panel()
        .Children()
        .expect("見出しの入れ物")
        .Size()
        .expect("見出しの数")
}

/// The `MenuFlyoutItem` of an ordinary item. `None` for separators, out of range
/// and the other kinds.
fn flyout_item(menu_bar: &naui_windows::MenuBar, path: &[usize]) -> Option<MenuFlyoutItem> {
    match menu_bar.native_item(path)? {
        MenuEntry::Item(item) => Some(item),
        _ => None,
    }
}

/// Headings become `Button` + `MenuFlyout`, and items become `MenuFlyoutItem`s.
fn menu_bar_menus_map_to_native(ui: &Ui) -> Result<()> {
    let menu_bar = ui.menu_bar()?;
    assert!(menu_bar.is_empty());

    menu_bar.set_menus(&[
        MenuSpec::new(
            "ファイル",
            [
                MenuItem::new("新規").shortcut(Shortcut::new('n')),
                MenuItem::separator(),
                MenuItem::new("保存")
                    .shortcut(Shortcut::new('s').shift(true))
                    .enabled(false),
            ],
        ),
        MenuSpec::new("表示", ["拡大", "縮小"]),
    ]);

    assert_eq!(menu_bar.len(), 2, "見出しの数");
    assert_eq!(menu_bar.menu_len(0), 3, "区切り線も 1 項目として数える");
    assert_eq!(menu_bar.menu_len(1), 2);
    assert_eq!(menu_bar.menu_len(9), 0, "範囲外は 0");
    assert_eq!(title_count(&menu_bar), 2, "見出しの数だけボタンが並ぶ");

    let flyout = menu_bar.native_flyout(0).expect("メニュー");
    assert_eq!(
        flyout.Items().expect("項目").Size().expect("項目の数"),
        3,
        "区切り線も 1 つとして並ぶ"
    );

    let first = flyout_item(&menu_bar, &[0, 0]).expect("先頭は項目");
    assert_eq!(first.Text().expect("文字").to_string(), "新規");
    assert!(first.IsEnabled().expect("有効かどうか"));
    assert_eq!(
        first
            .KeyboardAcceleratorTextOverride()
            .expect("右端の表示")
            .to_string(),
        "Ctrl+N",
        "ショートカットの表示は naui が添える"
    );
    assert!(
        menu_bar.native_item(&[0, 1]).is_none(),
        "区切り線に項目は無い"
    );

    let save = flyout_item(&menu_bar, &[0, 2]).expect("3 番目は項目");
    assert!(!save.IsEnabled().expect("有効かどうか"));
    assert_eq!(
        save.KeyboardAcceleratorTextOverride()
            .expect("右端の表示")
            .to_string(),
        "Ctrl+Shift+S"
    );
    assert!(menu_bar.native_item(&[9, 0]).is_none(), "範囲外は None");
    assert!(menu_bar.native_item(&[0, 9]).is_none(), "範囲外は None");
    assert!(menu_bar.native_flyout(9).is_none(), "範囲外は None");

    // ショートカットを指定しなければ右端には何も出ない。
    assert_eq!(
        flyout_item(&menu_bar, &[1, 0])
            .expect("項目")
            .KeyboardAcceleratorTextOverride()
            .expect("右端の表示")
            .to_string(),
        ""
    );

    assert!(menu_bar.is_item_enabled(&[0, 0]));
    assert!(!menu_bar.is_item_enabled(&[0, 1]), "区切り線は押せない");
    assert!(!menu_bar.is_item_enabled(&[0, 2]));

    // 項目ごとの指定と全体の指定は AND を取る。
    menu_bar.set_item_enabled(&[0, 2], true);
    assert!(flyout_item(&menu_bar, &[0, 2])
        .expect("項目")
        .IsEnabled()
        .expect("有効かどうか"));
    menu_bar.set_enabled(false);
    assert!(!menu_bar.is_item_enabled(&[0, 0]));
    assert!(!flyout_item(&menu_bar, &[0, 0])
        .expect("項目")
        .IsEnabled()
        .expect("有効かどうか"));
    menu_bar.set_enabled(true);
    assert!(
        menu_bar.is_item_enabled(&[0, 2]),
        "全体を戻すと項目ごとの指定が残る"
    );

    // 区切り線への set_item_enabled は無視する。
    menu_bar.set_item_enabled(&[0, 1], true);
    assert!(!menu_bar.is_item_enabled(&[0, 1]));

    menu_bar.set_menus(&[]);
    assert!(menu_bar.is_empty());
    assert!(menu_bar.native_item(&[0, 0]).is_none());
    assert_eq!(title_count(&menu_bar), 0);
    Ok(())
}

/// The clicked item arrives as a pair of (heading, item) indices.
///
/// `MenuFlyoutItem`'s `Click` cannot be triggered without showing the menu
/// (`MenuFlyout` provides peers for its items only once it is on screen). This looks
/// only at naui's path; the wiring from real clicks is verified by the integration
/// tests on macOS / GTK / Web, and on Windows by running the Gallery.
fn menu_bar_activation_notifies(ui: &Ui) -> Result<()> {
    let menu_bar = ui.menu_bar()?;
    menu_bar.set_menus(&[
        MenuSpec::new(
            "編集",
            [
                MenuItem::new("元に戻す"),
                MenuItem::separator(),
                MenuItem::new("やり直す").enabled(false),
            ],
        ),
        MenuSpec::new("表示", ["拡大"]),
    ]);

    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    menu_bar.on_activate(move |path| sink.borrow_mut().push(path.to_vec()));

    menu_bar.activate(&[0, 0]);
    assert_eq!(seen.borrow().as_slice(), [vec![0, 0]].as_slice());
    menu_bar.activate(&[0, 1]);
    menu_bar.activate(&[0, 2]);
    menu_bar.activate(&[9, 0]);
    menu_bar.activate(&[0, 9]);
    assert_eq!(
        seen.borrow().as_slice(),
        [vec![0, 0]].as_slice(),
        "区切り線・押せない項目・範囲外は通知しない"
    );

    menu_bar.activate(&[1, 0]);
    assert_eq!(
        seen.borrow().as_slice(),
        [vec![0, 0], vec![1, 0]].as_slice()
    );

    menu_bar.set_item_enabled(&[0, 2], true);
    menu_bar.activate(&[0, 2]);
    assert_eq!(
        seen.borrow().as_slice(),
        [vec![0, 0], vec![1, 0], vec![0, 2]].as_slice()
    );

    menu_bar.set_enabled(false);
    menu_bar.activate(&[0, 0]);
    assert_eq!(
        seen.borrow().as_slice(),
        [vec![0, 0], vec![1, 0], vec![0, 2]].as_slice(),
        "無効なメニューバーは通知しない"
    );
    Ok(())
}

/// A check item becomes a `ToggleMenuFlyoutItem` and a submenu a `MenuFlyoutSubItem`
/// holding its items. Function keys show their own names at the right edge.
fn menu_bar_submenus_and_checks_map_to_native(ui: &Ui) -> Result<()> {
    let menu_bar = ui.menu_bar()?;
    menu_bar.set_menus(&[MenuSpec::new(
        "表示",
        [
            MenuItem::new("サイドバー").checked(true),
            MenuItem::submenu(
                "拡大",
                [
                    MenuItem::new("拡大"),
                    MenuItem::new("開発")
                        .shortcut(Shortcut::function(12).primary(true).shift(true)),
                ],
            ),
            MenuItem::new("全画面").shortcut(Shortcut::function(11)),
        ],
    )]);

    let Some(MenuEntry::Toggle(sidebar)) = menu_bar.native_item(&[0, 0]) else {
        panic!("印のある項目は ToggleMenuFlyoutItem になること");
    };
    assert!(sidebar.IsChecked().expect("印"));
    let Some(MenuEntry::Submenu(zoom)) = menu_bar.native_item(&[0, 1]) else {
        panic!("サブメニューは MenuFlyoutSubItem になること");
    };
    assert_eq!(zoom.Text().expect("文字").to_string(), "拡大");
    assert_eq!(zoom.Items().expect("項目").Size().expect("数"), 2);
    let develop = flyout_item(&menu_bar, &[0, 1, 1]).expect("サブメニューの中の項目");
    assert_eq!(
        develop
            .KeyboardAcceleratorTextOverride()
            .expect("右端の表示")
            .to_string(),
        "Ctrl+Shift+F12"
    );
    assert_eq!(
        flyout_item(&menu_bar, &[0, 2])
            .expect("項目")
            .KeyboardAcceleratorTextOverride()
            .expect("右端の表示")
            .to_string(),
        "F11"
    );

    let seen = Rc::new(RefCell::new(Vec::new()));
    menu_bar.on_activate({
        let seen = seen.clone();
        let menu_bar = menu_bar.clone();
        move |path| {
            seen.borrow_mut()
                .push((path.to_vec(), menu_bar.is_item_checked(path)))
        }
    });
    menu_bar.activate(&[0, 0]);
    assert!(!sidebar.IsChecked().expect("印"), "選ぶと印が反転する");
    menu_bar.activate(&[0, 1]);
    menu_bar.activate(&[0, 1, 0]);
    assert_eq!(
        *seen.borrow(),
        vec![(vec![0, 0], false), (vec![0, 1, 0], false)],
        "サブメニューの見出しは選べない"
    );

    menu_bar.set_item_checked(&[0, 0], true);
    assert!(sidebar.IsChecked().expect("印"));
    assert_eq!(seen.borrow().len(), 2, "set_item_checked は通知しない");

    // サブメニューを止めると、中の項目も止まる。
    menu_bar.set_item_enabled(&[0, 1], false);
    assert!(!zoom.IsEnabled().expect("有効かどうか"));
    assert!(!develop.IsEnabled().expect("有効かどうか"));
    assert!(!menu_bar.is_item_enabled(&[0, 1, 0]));
    menu_bar.set_item_enabled(&[0, 1], true);
    assert!(develop.IsEnabled().expect("有効かどうか"));
    Ok(())
}

/// In a right-to-left layout the icons that point along the reading direction
/// (`ToolbarIcon::mirrors_in_rtl`: back, undo...) set `MirroredWhenRightToLeft` on
/// their `FontIcon`, in the toolbar, on a button and in the sidebar, as does the
/// breadcrumbs' chevron. The others (search, play) do not. XAML does not mirror a
/// glyph under a right-to-left `FlowDirection` by itself, so without the property
/// a back arrow keeps pointing left.
fn direction_icons_turn_in_a_right_to_left_layout(ui: &Ui) -> Result<()> {
    use naui_core::{NavItem, ToolbarItem};
    use naui_winui3::Microsoft::UI::Xaml::Controls::{FontIcon, NavigationViewItem};
    use naui_winui3::Microsoft::UI::Xaml::FlowDirection;

    let icons = [
        (ToolbarIcon::Back, true),
        (ToolbarIcon::Forward, true),
        (ToolbarIcon::Undo, true),
        (ToolbarIcon::Search, false),
        (ToolbarIcon::Play, false),
        (ToolbarIcon::Done, false),
    ];
    naui_core::set_app_layout_direction(Some(LayoutDirection::Rtl));
    let built = (|| -> Result<_> {
        let window = ui.window("向きのあるアイコン", 520.0, 300.0)?;
        let toolbar = ui.toolbar()?;
        toolbar.set_items(
            &icons
                .iter()
                .map(|&(icon, _)| ToolbarItem::new(icon, format!("{icon:?}")))
                .collect::<Vec<_>>(),
        );
        window.set_toolbar(&toolbar);
        let stack = ui.stack(Orientation::Vertical)?;
        let back = ui.button("戻る")?;
        back.set_icon(Some(ToolbarIcon::Back));
        let search = ui.button("検索")?;
        search.set_icon(Some(ToolbarIcon::Search));
        let crumbs = ui.breadcrumbs()?;
        crumbs.set_items(&NavItem::list(["ホーム", "書類", "今月"]));
        stack.append(&back);
        stack.append(&search);
        stack.append(&crumbs);
        let sidebar = ui.sidebar()?;
        sidebar.set_items(&[
            SidebarItem::new("戻る").icon(ToolbarIcon::Back),
            SidebarItem::new("検索").icon(ToolbarIcon::Search),
        ]);
        window.set_sidebar(&sidebar);
        window.set_child(&stack);
        Ok((window, toolbar, back, search, crumbs, sidebar))
    })();
    naui_core::set_app_layout_direction(None);
    let (window, toolbar, back, search, crumbs, sidebar) = built?;

    let mirrored = |icon: &FontIcon| {
        icon.MirroredWhenRightToLeft()
            .expect("MirroredWhenRightToLeft")
    };
    for (index, &(icon, expected)) in icons.iter().enumerate() {
        let glyph = toolbar
            .native_button(index)
            .expect("ツールバーのボタン")
            .Icon()
            .expect("アイコン")
            .cast::<FontIcon>()
            .expect("アイコンは FontIcon");
        assert_eq!(
            glyph.Glyph().expect("Glyph").to_string(),
            icon.fluent_glyph().to_string()
        );
        assert_eq!(mirrored(&glyph), expected, "ツールバーの {icon:?}");
    }

    let button_glyph = |button: &naui_windows::Button| {
        native::<XamlButton>(button)
            .Content()
            .and_then(|content| content.cast::<StackPanel>())
            .and_then(|row| row.Children())
            .and_then(|children| children.GetAt(0))
            .and_then(|glyph| glyph.cast::<FontIcon>())
            .expect("ボタンの先頭は FontIcon")
    };
    let back_glyph = button_glyph(&back);
    assert!(mirrored(&back_glyph), "ボタンの戻る");
    assert!(!mirrored(&button_glyph(&search)), "ボタンの検索");

    let menu = sidebar
        .native_navigation_view()
        .MenuItems()
        .expect("サイドバーの項目");
    let sidebar_glyph = |i: u32| {
        menu.GetAt(i)
            .and_then(|item| item.cast::<NavigationViewItem>())
            .and_then(|item| item.Icon())
            .and_then(|icon| icon.cast::<FontIcon>())
            .expect("サイドバーの項目の FontIcon")
    };
    assert!(mirrored(&sidebar_glyph(0)), "サイドバーの戻る");
    assert!(!mirrored(&sidebar_glyph(1)), "サイドバーの検索");

    let children = native::<StackPanel>(&crumbs)
        .Children()
        .expect("パンくずの子");
    let chevrons: Vec<FontIcon> = (0..children.Size().expect("子の数"))
        .filter_map(|i| children.GetAt(i).ok()?.cast::<FontIcon>().ok())
        .collect();
    assert_eq!(chevrons.len(), 2, "3 つの項目のあいだに区切りが 2 つ");
    for chevron in &chevrons {
        assert_eq!(chevron.Glyph().expect("Glyph").to_string(), "\u{E76C}");
        assert!(mirrored(chevron), "パンくずの区切り");
    }

    // 裏返すのは向きを継いでから。窓を出して、ボタンの矢印が右から左を継ぐまで待つ。
    let element = back_glyph
        .cast::<FrameworkElement>()
        .expect("FrameworkElement");
    let direction = || element.FlowDirection().expect("FlowDirection");
    window.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        direction() == FlowDirection::RightToLeft
    });
    assert_eq!(
        direction(),
        FlowDirection::RightToLeft,
        "矢印は窓の向きを継ぐこと"
    );
    window.close();
    Ok(())
}

// -------------------------------------------------------------- サイドバー

fn sidebar_fixture() -> Vec<SidebarSection> {
    vec![
        SidebarSection::untitled([
            SidebarItem::new("一般").icon(ToolbarIcon::Settings),
            SidebarItem::new("検索"),
        ]),
        SidebarSection::new(
            "場所",
            [
                SidebarItem::new("書類").icon(ToolbarIcon::Open),
                SidebarItem::new("共有").enabled(false),
            ],
        ),
    ]
}

fn sidebar_items_map_to_native(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::{
        NavigationViewItem, NavigationViewItemHeader, NavigationViewItemSeparator,
        NavigationViewPaneDisplayMode,
    };

    let sidebar = ui.sidebar()?;
    assert!(sidebar.is_empty());
    sidebar.set_sections(&sidebar_fixture());
    assert_eq!(sidebar.len(), 4, "見出しと区切りは数えない");

    let native = sidebar.native_navigation_view();
    let collapse = naui_core::SIDEBAR_COLLAPSE_CONTENT_WIDTH;
    assert!(sidebar.auto_collapse(), "既定で自動で畳む");
    assert_eq!(
        native.PaneDisplayMode().expect("表示形式"),
        NavigationViewPaneDisplayMode::Auto,
        "狭くなったら畳む判断は NavigationView に任せる"
    );
    assert_eq!(
        native.ExpandedModeThresholdWidth().expect("しきい値"),
        DEFAULT_SIDEBAR_WIDTH + collapse,
        "中身がこれより狭くなると帯になる"
    );
    assert_eq!(
        native.CompactModeThresholdWidth().expect("しきい値"),
        0.0,
        "帯ごと消える形 (LeftMinimal) にはしない"
    );
    sidebar.set_auto_collapse(false);
    assert!(!sidebar.auto_collapse());
    assert_eq!(
        native.PaneDisplayMode().expect("表示形式"),
        NavigationViewPaneDisplayMode::Left,
        "切ると左のペインのまま"
    );
    sidebar.set_auto_collapse(true);
    assert_eq!(
        native.PaneDisplayMode().expect("表示形式"),
        NavigationViewPaneDisplayMode::Auto
    );
    assert!(!native.IsSettingsVisible().expect("設定項目"));
    assert!(
        native.IsPaneToggleButtonVisible().expect("畳むボタン"),
        "標準の畳むボタンで開閉できる"
    );

    let menu = native.MenuItems().expect("項目");
    // 一般・検索 | 区切り | 場所 (見出し) | 書類・共有
    assert_eq!(menu.Size().expect("項目数"), 6);
    let at = |i: u32| menu.GetAt(i).expect("項目");
    assert!(at(2).cast::<NavigationViewItemSeparator>().is_ok());
    let header = at(3)
        .cast::<NavigationViewItemHeader>()
        .expect("見出しは NavigationViewItemHeader");
    let title = header
        .Content()
        .expect("見出しの中身")
        .cast::<IPropertyValue>()
        .expect("文字")
        .GetString()
        .expect("文字列");
    assert_eq!(title.to_string(), "場所");

    let first = at(0).cast::<NavigationViewItem>().expect("項目");
    let label = first
        .Content()
        .expect("項目の中身")
        .cast::<TextBlock>()
        .expect("文字は TextBlock");
    assert_eq!(
        label.TextTrimming().expect("省略"),
        naui_winui3::Microsoft::UI::Xaml::TextTrimming::CharacterEllipsis,
        "入りきらない文字は末尾を省略記号にする (字の途中で断ち切らない)"
    );
    // 空の参照は Err で返る。
    assert!(
        first.Icon().is_ok(),
        "アイコンを指定した項目は FontIcon を持つ"
    );
    let plain = at(1).cast::<NavigationViewItem>().expect("項目");
    assert!(plain.Icon().is_err(), "アイコンの無い項目は文字だけ");
    let shared = at(5).cast::<NavigationViewItem>().expect("項目");
    assert!(!shared.IsEnabled().expect("有効"), "選べない項目は無効");
    assert!(!shared.SelectsOnInvoked().expect("選ばれるか"));

    assert_eq!(native.OpenPaneLength().expect("幅"), DEFAULT_SIDEBAR_WIDTH);
    let divider = sidebar.native_divider();
    let divider_left = || divider.Margin().expect("仕切りの余白").Left;
    assert_eq!(
        divider_left(),
        DEFAULT_SIDEBAR_WIDTH - 3.0,
        "仕切りのつかみ代はペインの右端をまたぐ"
    );
    let resized = Rc::new(RefCell::new(Vec::new()));
    sidebar.on_resize({
        let resized = resized.clone();
        move |width| resized.borrow_mut().push(width)
    });
    sidebar.set_width(160.0);
    assert_eq!(native.OpenPaneLength().expect("幅"), 160.0);
    assert_eq!(divider_left(), 157.0, "仕切りもペインの端へ動く");
    assert_eq!(
        native.ExpandedModeThresholdWidth().expect("しきい値"),
        160.0 + collapse,
        "畳むしきい値も幅に付いてくる"
    );
    assert_eq!(sidebar.width(), 160.0);
    sidebar.set_width(-1.0);
    assert_eq!(sidebar.width(), 160.0, "おかしな幅は無視する");
    sidebar.set_width(40.0);
    assert_eq!(
        sidebar.width(),
        naui_core::SIDEBAR_MIN_WIDTH,
        "下限より狭くはならない"
    );
    sidebar.set_width(160.0);
    assert!(resized.borrow().is_empty(), "set_width では通知しない");

    let seen = Rc::new(RefCell::new(Vec::new()));
    sidebar.on_collapse({
        let seen = seen.clone();
        move |collapsed| seen.borrow_mut().push(collapsed)
    });
    assert!(!sidebar.is_collapsed());
    sidebar.set_collapsed(true);
    assert!(sidebar.is_collapsed());
    assert!(
        !native.IsPaneOpen().expect("ペイン"),
        "畳むとアイコンだけの帯になる (Windows の作法)"
    );
    assert!(native.IsPaneVisible().expect("ペイン"), "帯は残る");
    assert_eq!(
        sidebar.native_divider().Visibility().expect("仕切り"),
        naui_winui3::Microsoft::UI::Xaml::Visibility::Collapsed,
        "畳んだ帯の幅は変えられないので仕切りを隠す"
    );
    sidebar.set_collapsed(false);
    assert!(native.IsPaneOpen().expect("ペイン"));
    assert!(seen.borrow().is_empty(), "set_collapsed では通知しない");

    // 閉じている間に置いた幅が、開き直したときに使われる。
    sidebar.set_collapsed(true);
    sidebar.set_width(300.0);
    assert_eq!(sidebar.width(), 300.0);
    sidebar.set_collapsed(false);
    assert!(native.IsPaneOpen().expect("ペイン"));
    assert_eq!(
        native.OpenPaneLength().expect("幅"),
        300.0,
        "開き直すと閉じている間に置いた幅"
    );
    sidebar.set_width(160.0);

    sidebar.set_items(&SidebarItem::list(["春", "夏"]));
    assert_eq!(
        menu.Size().expect("項目数"),
        2,
        "まとまり 1 つなら区切りは無い"
    );
    Ok(())
}

fn sidebar_item_detail_and_menu(ui: &Ui) -> Result<()> {
    use naui_core::PopupItem;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{
        MenuFlyout, NavigationViewItem, ToggleMenuFlyoutItem,
    };
    use naui_winui3::Microsoft::UI::Xaml::DependencyObject;

    let sidebar = ui.sidebar()?;
    sidebar.set_items(&[
        SidebarItem::new("会話").detail("昨日").menu(vec![
            PopupItem::new("削除"),
            PopupItem::separator(),
            PopupItem::new("ピン留め").checked(true),
        ]),
        SidebarItem::new("メモ"),
        SidebarItem::new("共有")
            .menu(vec![PopupItem::new("削除")])
            .enabled(false),
    ]);
    let seen = Rc::new(RefCell::new(Vec::new()));
    sidebar.on_menu_select({
        let seen = seen.clone();
        move |index, path| seen.borrow_mut().push((index, path.to_vec()))
    });
    let menu = sidebar.native_navigation_view().MenuItems().expect("項目");
    let at = |i: u32| {
        menu.GetAt(i)
            .expect("項目")
            .cast::<NavigationViewItem>()
            .expect("NavigationViewItem")
    };

    let lines = at(0)
        .Content()
        .expect("項目の中身")
        .cast::<StackPanel>()
        .expect("2 行目のある項目は縦の StackPanel");
    let children = lines.Children().expect("行");
    assert_eq!(children.Size().expect("行数"), 2);
    let detail = children
        .GetAt(1)
        .expect("2 行目")
        .cast::<TextBlock>()
        .expect("2 行目は TextBlock");
    assert_eq!(detail.Text().expect("文字").to_string(), "昨日");
    assert!(
        at(1).Content().expect("中身").cast::<TextBlock>().is_ok(),
        "2 行目の無い項目は今までどおり TextBlock だけ"
    );
    // 中身が StackPanel のままでは、ナレーターに型の名前が読まれる。
    let name = |i: u32| {
        AutomationProperties::GetName(&at(i).cast::<DependencyObject>().expect("DependencyObject"))
            .expect("名前")
            .to_string()
    };
    assert_eq!(name(0), "会話 昨日", "2 行目のある項目は 2 行を名前にする");

    assert!(
        at(0)
            .ContextFlyout()
            .expect("メニュー")
            .cast::<MenuFlyout>()
            .is_ok(),
        "メニューのある項目は ContextFlyout に MenuFlyout を持つ"
    );
    assert!(
        at(1).ContextFlyout().is_err(),
        "メニューの無い項目には付けない"
    );
    assert!(at(2).ContextFlyout().is_err(), "選べない項目には付けない");

    sidebar.select_menu_item(0, &[1]);
    sidebar.select_menu_item(2, &[0]);
    sidebar.select_menu_item(5, &[0]);
    assert!(seen.borrow().is_empty(), "区切り・選べない行・範囲外は無視");
    sidebar.select_menu_item(0, &[0]);
    assert_eq!(*seen.borrow(), [(0, vec![0])]);
    assert_eq!(sidebar.selected(), None, "メニューを選んでも選択は変えない");

    // 印は項目のとおりに出す。選んでも、アプリが一覧を渡し直すまで変えない。
    sidebar.select_menu_item(0, &[2]);
    assert_eq!(seen.borrow().last(), Some(&(0, vec![2])));
    let pin = at(0)
        .ContextFlyout()
        .expect("メニュー")
        .cast::<MenuFlyout>()
        .expect("MenuFlyout")
        .Items()
        .expect("項目")
        .GetAt(2)
        .expect("ピン留め")
        .cast::<ToggleMenuFlyoutItem>()
        .expect("印のある項目は ToggleMenuFlyoutItem");
    assert!(
        pin.IsChecked().expect("印"),
        "選んでも印は項目の checked(true) のまま"
    );
    Ok(())
}

fn sidebar_selection_round_trips(ui: &Ui) -> Result<()> {
    let sidebar = ui.sidebar()?;
    sidebar.set_sections(&sidebar_fixture());
    let seen = Rc::new(RefCell::new(Vec::new()));
    sidebar.on_select({
        let seen = seen.clone();
        move |index| seen.borrow_mut().push(index)
    });
    let native = sidebar.native_navigation_view();
    let menu = native.MenuItems().expect("項目");
    let same = |a: windows_core::IInspectable, b: windows_core::IInspectable| {
        a.cast::<windows_core::IUnknown>()
            .expect("IUnknown")
            .as_raw()
            == b.cast::<windows_core::IUnknown>()
                .expect("IUnknown")
                .as_raw()
    };

    sidebar.set_selected(2);
    assert_eq!(sidebar.selected(), Some(2));
    assert!(
        same(
            native.SelectedItem().expect("選択"),
            menu.GetAt(4).expect("書類")
        ),
        "書類の項目 (見出しの後ろ) が選ばれる"
    );
    assert!(seen.borrow().is_empty(), "set_selected は通知しない");
    sidebar.set_selected(3);
    sidebar.set_selected(9);
    assert_eq!(sidebar.selected(), Some(2), "選べない・範囲外は無視");

    sidebar.select(1);
    assert_eq!(*seen.borrow(), [1], "select は通知する");
    sidebar.select(1);
    assert_eq!(*seen.borrow(), [1, 1], "同じ項目でも通知する");

    sidebar.set_selected(2);
    sidebar.set_sections(&sidebar_fixture());
    assert_eq!(sidebar.selected(), Some(2), "同じ番号が選べれば残る");
    sidebar.set_items(&SidebarItem::list(["ひとつ"]));
    assert_eq!(sidebar.selected(), None, "無くなった番号の選択は外れる");
    sidebar.set_selected(0);
    sidebar.clear_selection();
    assert_eq!(sidebar.selected(), None);
    assert_eq!(seen.borrow().len(), 2, "差し替えと解除は通知しない");
    Ok(())
}

/// The sidebar goes at the head of the content row (`CONTENT_ROW`), and the child
/// moves to its `Content`. Removing it returns the child to the content row.
///
/// As in the toast case, the window is not closed and is left to the app's exit.
fn sidebar_takes_the_content_row(ui: &Ui) -> Result<Deferred> {
    let window = ui.window("サイドバー", 480.0, 320.0)?;
    let stack = ui.stack(Orientation::Vertical)?;
    stack.append(&ui.label("中身")?);
    window.set_child(&stack);

    let rows = window
        .native_window()
        .Content()
        .expect("ウィンドウの中身")
        .cast::<Grid>()
        .expect("根は Grid")
        .Children()
        .expect("根の子");
    let first_in_content_row = || -> UIElement {
        rows.GetAt(2)
            .expect("行")
            .cast::<Grid>()
            .expect("行は Grid")
            .Children()
            .expect("行の子")
            .GetAt(0)
            .expect("先頭の子")
    };
    let child = stack.native_element();
    assert_eq!(first_in_content_row(), child, "最初は子がそのまま入る");

    let sidebar = ui.sidebar()?;
    sidebar.set_items(&SidebarItem::list(["一般"]));
    window.set_sidebar(&sidebar);
    // 中身の行には、NavigationView と仕切りを重ねた Grid が入る。
    let host = first_in_content_row()
        .cast::<Grid>()
        .expect("サイドバーの Grid")
        .Children()
        .expect("子");
    let navigation = sidebar
        .native_navigation_view()
        .cast::<UIElement>()
        .expect("要素化");
    let divider = sidebar
        .native_divider()
        .cast::<UIElement>()
        .expect("要素化");
    assert_eq!(
        host.GetAt(0).expect("先頭"),
        navigation,
        "サイドバーが中身の行に入る"
    );
    assert_eq!(
        host.GetAt(1).expect("2 番目"),
        divider,
        "仕切りがその上に重なる"
    );
    let content = sidebar
        .native_navigation_view()
        .Content()
        .expect("右の区画")
        .cast::<UIElement>()
        .expect("要素");
    assert_eq!(content, child, "子は右の区画へ移る");

    // 付けたまま子を差し替えても、右の区画に置かれる。
    let other = ui.stack(Orientation::Vertical)?;
    window.set_child(&other);
    let content = sidebar
        .native_navigation_view()
        .Content()
        .expect("右の区画")
        .cast::<UIElement>()
        .expect("要素");
    assert_eq!(content, other.native_element());

    window.clear_sidebar();
    let rows = window
        .native_window()
        .Content()
        .expect("ウィンドウの中身")
        .cast::<Grid>()
        .expect("根は Grid")
        .Children()
        .expect("根の子");
    let head = rows
        .GetAt(2)
        .expect("行")
        .cast::<Grid>()
        .expect("行は Grid")
        .Children()
        .expect("行の子")
        .GetAt(0)
        .expect("先頭の子");
    assert_eq!(head, other.native_element(), "外すと子が中身の行へ戻る");
    assert!(
        sidebar.native_navigation_view().Content().is_err(),
        "サイドバーは中身を手放す (空の参照は Err で返る)"
    );
    window.clear_sidebar(); // 付いていなければ何もしない
    Ok(Box::new(|| Ok(())))
}

/// `AdaptivePanes` is a `TwoPaneView` set up from naui's values: the breakpoint as
/// `MinWideModeWidth`, the list's width as `Pane1Length`, never stacking the panes,
/// and `PanePriority` following `show`. It shows one pane below the breakpoint, even
/// when first laid out that narrow, and the back button, which has an accessible
/// name, returns to the list and notifies. Focus leaves the pane that is hidden.
fn adaptive_panes_follow_their_width(ui: &Ui) -> Result<()> {
    use naui_core::Pane;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{
        Control, TwoPaneViewMode, TwoPaneViewPriority, TwoPaneViewTallModeConfiguration,
    };
    use naui_winui3::Microsoft::UI::Xaml::{DependencyObject, FocusState, Visibility};

    let window = ui.window("一覧と詳細", 900.0, 400.0)?;
    let outer = ui.stack(Orientation::Vertical)?;
    outer.set_sizing(Sizing::fixed(800.0, 300.0));
    let panes = ui.adaptive_panes()?;
    panes.set_sizing(Sizing::fill());
    let list = ui.button("一覧")?;
    let detail = ui.label("詳細")?;
    panes.set_list(&list);
    panes.set_detail(&detail);
    outer.append(&panes);
    window.set_child(&outer);
    let backs = Rc::new(Cell::new(0));
    panes.on_back({
        let backs = backs.clone();
        move || backs.set(backs.get() + 1)
    });

    let native = panes.native_two_pane_view();
    let back = panes.native_back_button();
    assert_eq!(
        native.MinWideModeWidth().expect("MinWideModeWidth"),
        naui_core::DEFAULT_PANES_BREAKPOINT
    );
    assert_eq!(
        native.Pane1Length().expect("Pane1Length").Value,
        naui_core::DEFAULT_LIST_PANE_WIDTH
    );
    assert_eq!(
        native
            .TallModeConfiguration()
            .expect("TallModeConfiguration"),
        TwoPaneViewTallModeConfiguration::SinglePane,
        "縦に積む並びは使わないこと"
    );
    assert!(!panes.is_collapsed(), "並ぶ前は 2 区画であること");
    assert_eq!(
        back.Visibility().expect("Visibility"),
        Visibility::Collapsed
    );

    panes.show(Pane::Detail);
    assert_eq!(
        native.PanePriority().expect("PanePriority"),
        TwoPaneViewPriority::Pane2,
        "show で PanePriority が変わること"
    );
    panes.set_breakpoint(700.0);
    assert_eq!(native.MinWideModeWidth().expect("MinWideModeWidth"), 700.0);
    panes.set_list_width(200.0);
    assert_eq!(native.Pane1Length().expect("Pane1Length").Value, 200.0);
    assert_eq!(panes.list_width(), 200.0);

    panes.go_back();
    assert_eq!(backs.get(), 1, "go_back で on_back が呼ばれること");
    assert_eq!(
        native.PanePriority().expect("PanePriority"),
        TwoPaneViewPriority::Pane1
    );

    assert_eq!(
        AutomationProperties::GetName(&back.cast::<DependencyObject>().expect("DependencyObject"))
            .expect("Name")
            .to_string(),
        naui_core::ui_strings().back,
        "戻るボタンは読み上げられる名前を持つこと"
    );

    // 最初の配置から狭い。TwoPaneView の Mode は SinglePane から変わらないので
    // ModeChanged は来ない。
    outer.set_sizing(Sizing::fixed(500.0, 300.0));
    window.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || panes.is_collapsed());
    assert_eq!(native.Mode().expect("Mode"), TwoPaneViewMode::SinglePane);
    assert!(panes.is_collapsed(), "最初から狭くても 1 区画と分かること");
    assert_eq!(
        back.Visibility().expect("Visibility"),
        Visibility::Collapsed
    );

    // 一覧にフォーカスがあるまま詳細へ移ると、フォーカスは戻るボタンへ移る
    // (詳細はラベルだけで、フォーカスを受けない)。
    // 窓が前面に無くても (GotFocus が届かなくても) 移ること。
    let list_control = list.native_element().cast::<Control>().expect("Control");
    pump_until(FOCUS_TIMEOUT, || list.request_focus());
    assert_ne!(
        list_control.FocusState().expect("FocusState"),
        FocusState::Unfocused
    );

    panes.show(Pane::Detail);
    assert_eq!(
        back.Visibility().expect("Visibility"),
        Visibility::Visible,
        "詳細だけのときは戻るボタンが出ること"
    );
    assert_ne!(
        back.FocusState().expect("FocusState"),
        FocusState::Unfocused,
        "隠れた一覧からフォーカスが戻るボタンへ移ること"
    );

    automation::invoke(&back.cast::<UIElement>().expect("UIElement"));
    pump_until(Duration::from_millis(200), || backs.get() == 2);
    assert_eq!(backs.get(), 2, "戻るボタンで on_back が呼ばれること");
    assert_eq!(panes.visible_pane(), Pane::List);
    assert_eq!(
        back.Visibility().expect("Visibility"),
        Visibility::Collapsed
    );
    assert_ne!(
        list_control.FocusState().expect("FocusState"),
        FocusState::Unfocused,
        "戻ると、隠れた戻るボタンからフォーカスが一覧へ移ること"
    );

    // 戻るボタンにフォーカスがあるまま広げると、ボタンだけが隠れる。フォーカスは
    // 詳細が受けないので一覧へ。
    panes.show(Pane::Detail);
    assert_ne!(
        back.FocusState().expect("FocusState"),
        FocusState::Unfocused
    );
    outer.set_sizing(Sizing::fixed(800.0, 300.0));
    pump_until(SCROLL_LAYOUT_TIMEOUT, || !panes.is_collapsed());
    assert!(!panes.is_collapsed(), "広げれば 2 区画に戻ること");
    assert_eq!(
        back.Visibility().expect("Visibility"),
        Visibility::Collapsed
    );
    assert_ne!(
        list_control.FocusState().expect("FocusState"),
        FocusState::Unfocused,
        "隠れた戻るボタンからフォーカスが一覧へ移ること"
    );
    window.close();
    Ok(())
}

/// A Stack with a breakpoint lays its children out side by side once it is at least
/// that wide (its padding included) and one above the other below it, switching on the
/// dispatcher after the layout pass that changed its width. Going back takes a few
/// pixels less. The width comes from a fixed-width parent, so the window's frame does
/// not matter. Where the window is never laid out, it passes without checking.
fn stack_breakpoint_follows_its_width(ui: &Ui) -> Result<()> {
    let window = ui.window("しきい値", 900.0, 400.0)?;
    let outer = ui.stack(Orientation::Vertical)?;
    outer.set_sizing(Sizing::fixed(700.0, 300.0));
    let form = ui.stack(Orientation::Vertical)?;
    form.set_sizing(Sizing::fill_width());
    form.set_padding(naui_core::Padding::all(10.0));
    let first = ui.button("前")?;
    let last = ui.button("後")?;
    form.append(&first);
    form.append(&last);
    outer.append(&form);
    window.set_child(&outer);
    form.set_breakpoint(Some(naui_core::Breakpoint::new(
        500.0,
        Orientation::Horizontal,
    )));
    assert_eq!(
        form.current_orientation(),
        Orientation::Vertical,
        "並ぶ前は自分の向きのままであること"
    );
    window.show();
    let grid = native::<Grid>(&form);
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        form.current_orientation() == Orientation::Horizontal
    });
    if grid.ActualWidth().unwrap_or(0.0) <= 0.0 {
        println!("     (並べられない環境なので、確かめずに通す)");
        window.close();
        return Ok(());
    }
    assert_eq!(
        form.current_orientation(),
        Orientation::Horizontal,
        "しきい値より広ければ横に並ぶこと: 幅 {:?}",
        grid.ActualWidth()
    );
    assert_eq!(form.orientation(), Orientation::Vertical);
    assert_eq!(
        Grid::GetColumn(&native::<FrameworkElement>(&last)).expect("列"),
        1,
        "子が横の列に並ぶこと"
    );

    for (width, expected, message) in [
        (480.0, Orientation::Vertical, "しきい値より狭ければ縦に積む"),
        (496.0, Orientation::Vertical, "しきい値に届くまでは縦のまま"),
        (500.0, Orientation::Horizontal, "ちょうどしきい値で横に並ぶ"),
        (
            494.0,
            Orientation::Horizontal,
            "しきい値のすぐ下では戻らない",
        ),
        (490.0, Orientation::Vertical, "遊びを越えて狭まれば縦に戻る"),
    ] {
        outer.set_sizing(Sizing::fixed(width, 300.0));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            grid.ActualWidth()
                .is_ok_and(|actual| (actual - width).abs() < 0.5)
                && form.current_orientation() == expected
        });
        // 変わらないはずの所では、予約が走るまで待ってから見る。
        pump_until(Duration::from_millis(200), || false);
        assert_eq!(
            form.current_orientation(),
            expected,
            "{message} (幅 {width}、実際 {:?})",
            grid.ActualWidth()
        );
    }

    form.set_breakpoint(None);
    assert_eq!(
        form.current_orientation(),
        Orientation::Vertical,
        "しきい値を外すと自分の向きへすぐ戻ること"
    );
    window.close();
    Ok(())
}

/// `NavigationView` forgets that the pane was closed when `PaneDisplayMode` changes,
/// and reopens it if it is wide enough. This only happens once its template is
/// applied, so messages are pumped until it is loaded; in environments where it never
/// is (CI), the case passes without checking.
fn sidebar_auto_collapse_toggle_keeps_collapsed(ui: &Ui) -> Result<()> {
    let window = ui.window("自動で畳む", 900.0, 400.0)?;
    window.set_child(&ui.label("中身")?);
    let sidebar = ui.sidebar()?;
    sidebar.set_items(&SidebarItem::list(["一般", "詳細"]));
    window.set_sidebar(&sidebar);
    window.show();
    let native = sidebar.native_navigation_view();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || native.IsLoaded().unwrap_or(false));
    if !native.IsLoaded().unwrap_or(false) {
        println!("     (読み込まれない環境なので、確かめずに通す)");
        window.close();
        return Ok(());
    }

    let seen = Rc::new(RefCell::new(Vec::new()));
    sidebar.on_collapse({
        let seen = Rc::clone(&seen);
        move |collapsed| seen.borrow_mut().push(collapsed)
    });
    // 開閉の通知はアニメーションの後に届くので、切り替えるたびに少し回す。
    let toggle = |auto: bool| {
        sidebar.set_auto_collapse(auto);
        pump_until(Duration::from_millis(300), || false);
        sidebar.is_collapsed()
    };
    sidebar.set_collapsed(true);
    let collapsed_off = toggle(false);
    let collapsed_on = toggle(true);
    sidebar.set_collapsed(false);
    let open_off = !toggle(false);
    let open_on = !toggle(true);
    window.close();

    assert!(collapsed_off, "切っても畳んだまま");
    assert!(collapsed_on, "入れ直しても畳んだまま");
    assert!(open_off, "開いていれば開いたまま");
    assert!(open_on);
    assert!(seen.borrow().is_empty(), "切り替えでは通知しない");
    Ok(())
}

/// In a right-to-left layout the back arrow of `AdaptivePanes` points right, as in
/// `NavigationView`'s back button: it is the `E72B` glyph in a `FontIcon` with
/// `MirroredWhenRightToLeft`. XAML does not mirror text, so a glyph (or a
/// `SymbolIcon`) under a right-to-left `FlowDirection` alone keeps pointing left.
fn adaptive_panes_back_arrow_turns_in_a_right_to_left_layout(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::{FontIcon, Panel};
    use naui_winui3::Microsoft::UI::Xaml::FlowDirection;

    naui_core::set_app_layout_direction(Some(LayoutDirection::Rtl));
    let built = (|| -> Result<_> {
        let window = ui.window("戻る矢印", 400.0, 300.0)?;
        let panes = ui.adaptive_panes()?;
        panes.set_list(&ui.label("一覧")?);
        panes.set_detail(&ui.label("詳細")?);
        window.set_child(&panes);
        Ok((window, panes))
    })();
    naui_core::set_app_layout_direction(None);
    let (window, panes) = built?;

    let icon = panes
        .native_back_button()
        .Content()
        .and_then(|content| content.cast::<Panel>())
        .and_then(|row| row.Children())
        .and_then(|children| children.GetAt(0))
        .expect("戻るボタンの中身の先頭");
    let icon = icon
        .cast::<FontIcon>()
        .unwrap_or_else(|_| panic!("矢印は FontIcon であること"));
    assert_eq!(icon.Glyph().expect("Glyph").to_string(), "\u{E72B}");
    assert!(
        icon.MirroredWhenRightToLeft()
            .expect("MirroredWhenRightToLeft"),
        "右から左では矢印を裏返すこと"
    );
    // 向きは木に入ってから継ぐ。戻るボタンは詳細だけのときに出るもので、詳細の側は
    // TwoPaneView のテンプレートの中なので、詳細を出して窓を出し、並ぶまで待つ。
    let element = icon.cast::<FrameworkElement>().expect("FrameworkElement");
    let direction = || element.FlowDirection().expect("FlowDirection");
    panes.show(naui_core::Pane::Detail);
    window.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        direction() == FlowDirection::RightToLeft
    });
    assert_eq!(
        direction(),
        FlowDirection::RightToLeft,
        "矢印は窓の向きを継ぐこと"
    );
    window.close();
    Ok(())
}

/// A sidebar collapsed automatically expands again when the window widens, unless it
/// was collapsed with `set_collapsed` in between. Closing the already-closed pane does
/// not change `IsPaneOpen`, so `NavigationView` would not learn that it was closed on
/// purpose. As above, it passes without checking where it is never loaded.
fn sidebar_set_collapsed_overrides_auto_expand(ui: &Ui) -> Result<()> {
    let window = ui.window("自動で開き直す", 900.0, 400.0)?;
    window.set_child(&ui.label("中身")?);
    let sidebar = ui.sidebar()?;
    sidebar.set_items(&SidebarItem::list(["一般", "詳細"]));
    window.set_sidebar(&sidebar);
    window.show();
    let native = sidebar.native_navigation_view();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || native.IsLoaded().unwrap_or(false));
    if !native.IsLoaded().unwrap_or(false) {
        println!("     (読み込まれない環境なので、確かめずに通す)");
        window.close();
        return Ok(());
    }

    let seen = Rc::new(RefCell::new(Vec::new()));
    sidebar.on_collapse({
        let seen = Rc::clone(&seen);
        move |collapsed| seen.borrow_mut().push(collapsed)
    });
    let resize = |width: f64| {
        window.set_size(width, 400.0);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            native
                .ActualWidth()
                .is_ok_and(|actual| (actual - width).abs() < 40.0)
        });
        // 開閉の通知はアニメーションの後に届く。
        pump_until(Duration::from_millis(300), || false);
        sidebar.is_collapsed()
    };
    let narrowed = resize(400.0);
    let widened = !resize(900.0);
    let notified = seen.borrow().clone();
    let narrowed_again = resize(400.0);
    seen.borrow_mut().clear();
    sidebar.set_collapsed(true);
    pump_until(Duration::from_millis(300), || false);
    let silent = seen.borrow().is_empty();
    let stays = resize(900.0);
    window.close();

    assert!(narrowed, "狭めると畳む");
    assert!(widened, "広げると開き直す");
    assert_eq!(notified, [true, false], "自動の開閉は通知する");
    assert!(narrowed_again);
    assert!(silent, "set_collapsed では通知しない");
    assert!(stays, "set_collapsed で畳み直したものは、広げても開かない");
    Ok(())
}

/// A sidebar collapsed automatically expands again when the window widens, even if
/// the pane was opened over the content with the toggle button in between and is
/// still open when it widens, and it does not collapse even for a moment on the way.
/// One the user collapses in the wide window stays collapsed. As above, it passes
/// without checking where it is never loaded.
fn sidebar_overlay_open_still_expands_on_widen(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::DependencyObject;
    use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;

    let window = ui.window("重ねたまま広げる", 900.0, 400.0)?;
    window.set_child(&ui.label("中身")?);
    let sidebar = ui.sidebar()?;
    sidebar.set_items(&SidebarItem::list(["一般", "詳細"]));
    window.set_sidebar(&sidebar);
    window.show();
    let native = sidebar.native_navigation_view();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || native.IsLoaded().unwrap_or(false));
    if !native.IsLoaded().unwrap_or(false) {
        println!("     (読み込まれない環境なので、確かめずに通す)");
        window.close();
        return Ok(());
    }

    let seen = Rc::new(RefCell::new(Vec::new()));
    sidebar.on_collapse({
        let seen = Rc::clone(&seen);
        move |collapsed| seen.borrow_mut().push(collapsed)
    });
    // 畳まれたかを回すたびに見る (一瞬畳んでから開き直すのも見逃さない)。
    let resize = |width: f64| {
        window.set_size(width, 400.0);
        let mut collapsed = Vec::new();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            collapsed.push(sidebar.is_collapsed());
            native
                .ActualWidth()
                .is_ok_and(|actual| (actual - width).abs() < 40.0)
        });
        // 重ねたペインを閉じる手順は後から走り、開閉の通知はアニメーションの
        // 後に届く。
        pump_until(Duration::from_millis(500), || {
            collapsed.push(sidebar.is_collapsed());
            false
        });
        collapsed.push(sidebar.is_collapsed());
        collapsed
    };
    // 利用者と同じく、テンプレートのハンバーガーボタンを押す。
    let toggle = native
        .cast::<DependencyObject>()
        .and_then(|native| VisualTreeHelper::GetChild(&native, 0))
        .and_then(|root| root.cast::<FrameworkElement>())
        .and_then(|root| root.FindName(&HSTRING::from("TogglePaneButton")))
        .and_then(|button| button.cast::<UIElement>())
        .expect("NavigationView のテンプレートに TogglePaneButton が無い");

    let narrowed = resize(400.0).last() == Some(&true);
    automation::invoke(&toggle);
    pump_until(Duration::from_millis(300), || false);
    let overlaid = !sidebar.is_collapsed();
    let widened = resize(900.0);
    let collapsed_while_widening = widened.iter().filter(|&&collapsed| collapsed).count();
    let notified = seen.borrow().clone();
    // 広い窓でハンバーガーを押して畳んだものは、開き直さない。
    automation::invoke(&toggle);
    pump_until(Duration::from_millis(300), || false);
    let closed_by_user = sidebar.is_collapsed();
    window.close();

    assert!(narrowed, "狭めると畳む");
    assert!(overlaid, "ハンバーガーで中身の上に開く");
    assert_eq!(
        collapsed_while_widening,
        0,
        "重ねたまま広げても、畳まずに展開する (見た {} 回のうち畳まれていた回数)",
        widened.len()
    );
    assert_eq!(
        notified,
        [true, false],
        "畳む・開くの 2 回だけで、広げたときに畳んだと通知しない"
    );
    assert!(closed_by_user, "広い窓で利用者が畳んだものは畳んだまま");
    Ok(())
}

// ------------------------------------------------------------------ 画像

/// The maximum time to wait for loading. It is a 1-pixel BMP, so it normally
/// finishes instantly.
const IMAGE_LOAD_TIMEOUT: Duration = Duration::from_secs(10);

/// A real file at a path containing Japanese can be loaded both by path and by
/// `file:` URL.
///
/// `BitmapImage` loading is asynchronous, and `SetSource` succeeds even if the
/// location cannot be read. It waits until `ImageOpened` arrives and the pixel size
/// can be obtained.
fn image_loads_from_japanese_path(ui: &Ui) -> Result<()> {
    let dir = std::env::temp_dir().join(format!("naui 画像テスト {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時フォルダを作れない");
    let path = dir.join("写真 #1.bmp");
    std::fs::write(&path, bmp_2x1()).expect("画像を書き出せない");
    let path = path.to_str().expect("一時パスが UTF-8 でない").to_string();

    // 画面のツリーに入っていない `BitmapImage` は読み込みを始めないので、
    // ウィンドウに載せて出す。
    let window = ui.window("画像", 160.0, 120.0)?;
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        for source in [path.clone(), naui_core::media::file_url(&path)] {
            let image = ui.image(&source)?;
            window.set_child(&image);
            window.show();
            let bitmap = xaml_image(&image)
                .Source()
                .and_then(|bitmap| bitmap.cast::<BitmapImage>())
                .expect("Image の中身が BitmapImage でない");
            let opened = Arc::new(AtomicBool::new(false));
            let flag = opened.clone();
            bitmap
                .ImageOpened(&RoutedEventHandler::new(move |_, _| {
                    flag.store(true, Ordering::Relaxed);
                    Ok(())
                }))
                .expect("ImageOpened を購読できない");

            pump_until(IMAGE_LOAD_TIMEOUT, || opened.load(Ordering::Relaxed));
            assert!(
                opened.load(Ordering::Relaxed),
                "{} 秒待っても ImageOpened が届かない ({source})",
                IMAGE_LOAD_TIMEOUT.as_secs()
            );
            assert_eq!(
                (bitmap.PixelWidth().ok(), bitmap.PixelHeight().ok()),
                (Some(2), Some(1)),
                "読めた画素の大きさ ({source})"
            );
        }
        Ok(())
    }));
    window.close();
    let _ = std::fs::remove_dir_all(&dir);
    match outcome {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

const RED_SVG: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="24" height="16" viewBox="0 0 24 16">
  <rect width="24" height="16" fill="#ff0000"/>
</svg>"##;

/// The empty `Border` in an image's host whose size is the natural size asked for.
fn natural_size(image: &naui_windows::Image) -> (f64, f64) {
    let children = native::<Grid>(image).Children().expect("ホストの子");
    let natural = (0..children.Size().expect("ホストの子の数"))
        .filter_map(|index| children.GetAt(index).ok())
        .find_map(|element| {
            element
                .cast::<naui_winui3::Microsoft::UI::Xaml::Controls::Border>()
                .ok()
        })
        .expect("大きさを求める Border");
    (
        natural.Width().unwrap_or(f64::NAN),
        natural.Height().unwrap_or(f64::NAN),
    )
}

/// An SVG on the network (served over HTTP on the loopback here) is fetched and shown
/// like bytes: it gets its natural size from its document, and an SVGZ served
/// without `Content-Encoding` is unpacked. A document arriving after the image has
/// been replaced is not shown.
fn network_svg_takes_its_size(ui: &Ui) -> Result<()> {
    use std::io::{Read, Write};

    const BODY: &str =
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect/></svg>"#;
    let svgz = {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(BODY.as_bytes()).expect("gzip に書けない");
        encoder.finish().expect("gzip を閉じられない")
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("待ち受けられない");
    let base = format!("http://{}", listener.local_addr().expect("待ち受けの番地"));
    // .svgz には gzip のまま (Content-Encoding を付けずに) 返す。
    // プロセスが終わるまで応え続ける。
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => request.extend_from_slice(&buffer[..read]),
                }
            }
            let line = request.split(|&byte| byte == b'\r').next().unwrap_or(&[]);
            let body: &[u8] = if line.windows(5).any(|window| window == b".svgz") {
                &svgz
            } else {
                BODY.as_bytes()
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(body);
        }
    });

    for path in ["icon.svg", "icon.svgz"] {
        let url = format!("{base}/{path}");
        let image = ui.image(&url)?;
        pump_until(IMAGE_LOAD_TIMEOUT, || natural_size(&image) == (40.0, 20.0));
        assert_eq!(
            natural_size(&image),
            (40.0, 20.0),
            "文書から大きさを求める ({path})"
        );
        assert!(
            xaml_image(&image)
                .Source()
                .and_then(|source| source.cast::<SvgImageSource>())
                .is_ok(),
            "取ってきた SVG を SvgImageSource で読む ({path})"
        );
        assert_eq!(image.source(), url, "取ってきても場所はそのまま");
    }

    // 取りに行っているあいだに別の画像へ替えたら、届いた文書は出さない。
    let image = ui.image(&format!("{base}/icon.svg"))?;
    image.set_bytes(RED_SVG.as_bytes());
    pump_until(Duration::from_secs(2), || false);
    assert_eq!(
        natural_size(&image),
        (24.0, 16.0),
        "前の SVG で上書きしない"
    );
    Ok(())
}

/// An SVG written in UTF-16 (either byte order, with its mark) is recognized as SVG
/// and actually opened by `SvgImageSource`, as UTF-8 is.
///
/// The load status `SetSourceAsync` ends with is read directly: a broken document
/// ends in `InvalidFormat`, which tells that the check can fail.
fn svg_opens_in_utf16(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Media::Imaging::SvgImageSourceLoadStatus;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    let utf16 = |little: bool| -> Vec<u8> {
        let doc = RED_SVG.replace("UTF-8", "UTF-16");
        let bom: &[u8] = if little { b"\xFF\xFE" } else { b"\xFE\xFF" };
        bom.iter()
            .copied()
            .chain(doc.encode_utf16().flat_map(move |unit| {
                if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                }
            }))
            .collect()
    };
    let cases: [(&str, Vec<u8>, bool); 4] = [
        ("UTF-8", RED_SVG.as_bytes().to_vec(), true),
        ("UTF-16LE", utf16(true), true),
        ("UTF-16BE", utf16(false), true),
        (
            "壊れた SVG",
            b"<svg width='24' height='16'><rect".to_vec(),
            false,
        ),
    ];

    // 画面のツリーに入っていない画像は読み込みを始めないので、ウィンドウに載せて出す。
    let window = ui.window("SVG", 160.0, 120.0)?;
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        for (name, bytes, expect_open) in &cases {
            let image = ui.image("")?;
            window.set_child(&image);
            window.show();
            image.set_bytes(bytes);
            let svg = xaml_image(&image)
                .Source()
                .and_then(|source| source.cast::<SvgImageSource>())
                .unwrap_or_else(|_| panic!("{name} を SvgImageSource で読まない"));
            assert_eq!(natural_size(&image), (24.0, 16.0), "{name} の大きさ");

            // naui が渡したのと同じバイト列を、結果を受け取れる形でもう一度読ませる。
            let stream = InMemoryRandomAccessStream::new().expect("ストリームを作れない");
            let writer = DataWriter::CreateDataWriter(&stream).expect("DataWriter を作れない");
            writer.WriteBytes(bytes).expect("書けない");
            writer
                .StoreAsync()
                .and_then(|store| store.join())
                .expect("書き込みが終わらない");
            writer.DetachStream().expect("ストリームを外せない");
            stream.Seek(0).expect("先頭へ戻れない");
            let load = svg
                .SetSourceAsync(&stream)
                .expect("SetSourceAsync を呼べない");
            // AsyncStatus (windows-future) の 0 が Started。それ以外になれば終わっている。
            pump_until(IMAGE_LOAD_TIMEOUT, || {
                load.Status().is_ok_and(|status| status.0 != 0)
            });
            let status = load.GetResults().expect("読み込みの結果が届かない");
            assert_eq!(
                status == SvgImageSourceLoadStatus::Success,
                *expect_open,
                "{name} の読み込みの結果: {status:?}"
            );
        }
        Ok(())
    }));
    window.close();
    match outcome {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// Bytes become a `BitmapImage` read from a stream, SVG an `SvgImageSource` whose
/// natural size comes from the document, and pixels are checked against their size.
fn image_takes_bytes_pixels_and_svg(ui: &Ui) -> Result<()> {
    let image = ui.image("")?;
    image.set_bytes(&bmp_solid(4, 2));
    assert!(image.is_loaded(), "バイト列の画像が置かれる");
    assert_eq!(image.source(), "");
    assert!(
        xaml_image(&image)
            .Source()
            .and_then(|source| source.cast::<BitmapImage>())
            .is_ok(),
        "ラスター画像は BitmapImage で読む"
    );

    image.set_bytes(RED_SVG.as_bytes());
    assert!(
        xaml_image(&image)
            .Source()
            .and_then(|source| source.cast::<SvgImageSource>())
            .is_ok(),
        "SVG は SvgImageSource で読む"
    );
    assert_eq!(natural_size(&image), (24.0, 16.0), "SVG の大きさを求める");
    // 寸法も viewBox も持たない SVG は、ブラウザと同じ 300×150 で出す (Auto が 0 にならない)。
    image.set_bytes(
        br#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"#,
    );
    assert_eq!(
        natural_size(&image),
        (300.0, 150.0),
        "寸法の無い SVG の大きさ"
    );

    image.set_pixels(3, 2, &[0, 0, 255, 255].repeat(6))?;
    assert!(
        xaml_image(&image)
            .Source()
            .and_then(|source| source.cast::<BitmapImage>())
            .is_ok(),
        "画素は PNG にして BitmapImage で読む"
    );
    assert!(image.set_pixels(3, 3, &[0; 4]).is_err());

    // 名前の # は URL のフラグメントではない。パスでも file: の URL でも SVG として読む。
    let path = std::env::temp_dir().join(format!("naui-svg#{}.svg", std::process::id()));
    std::fs::write(&path, RED_SVG).expect("SVG を書き出せない");
    image.set_source(path.to_str().expect("UTF-8 のパス"));
    assert!(
        xaml_image(&image)
            .Source()
            .and_then(|source| source.cast::<SvgImageSource>())
            .is_ok(),
        "SVG ファイルも SvgImageSource で読む"
    );
    assert_eq!(natural_size(&image), (24.0, 16.0));

    // file: の URL で渡しても、手元のファイルとして大きさを求める。
    image.set_source("");
    image.set_source(&naui_core::media::file_url(
        path.to_str().expect("UTF-8 のパス"),
    ));
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        natural_size(&image),
        (24.0, 16.0),
        "file: の SVG の大きさを求める"
    );

    // gzip で包んだ .svgz は展開してから SvgImageSource に渡す。
    let svgz = {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(RED_SVG.as_bytes())
            .expect("gzip に書けない");
        encoder.finish().expect("gzip を閉じられない")
    };
    let path = std::env::temp_dir().join(format!("naui-svg-{}.svgz", std::process::id()));
    std::fs::write(&path, &svgz).expect("SVGZ を書き出せない");
    image.set_source(path.to_str().expect("UTF-8 のパス"));
    let _ = std::fs::remove_file(&path);
    assert!(
        xaml_image(&image)
            .Source()
            .and_then(|source| source.cast::<SvgImageSource>())
            .is_ok(),
        "SVGZ ファイルも SvgImageSource で読む"
    );
    assert_eq!(natural_size(&image), (24.0, 16.0), "SVGZ の大きさを求める");

    image.set_bytes(&svgz);
    assert_eq!(natural_size(&image), (24.0, 16.0), "SVGZ のバイト列も読む");
    Ok(())
}

/// The WinUI `Image` inside naui's `Image`. It sits on a `Canvas` in the host `Grid`.
fn xaml_image(image: &naui_windows::Image) -> XamlImage {
    let children = native::<Grid>(image).Children().expect("ホストの子");
    (0..children.Size().expect("ホストの子の数"))
        .filter_map(|index| children.GetAt(index).ok())
        .find_map(|element| element.cast::<XamlCanvas>().ok())
        .and_then(|stage| stage.Children().and_then(|c| c.GetAt(0)).ok())
        .and_then(|element| element.cast::<XamlImage>().ok())
        .expect("Image の中身が WinUI の Image でない")
}

/// An image's natural size is its pixel size, as on the other backends. In a
/// vertical `Scroll`, a `Fill`-width image keeps its pixel height instead of growing
/// to the width with the aspect ratio, and a `Fill` image takes the viewport's
/// leftover height.
///
/// Messages are pumped until it is laid out; in environments where it never is
/// (CI), the sizes pass without checking.
fn image_natural_size_is_its_pixels(ui: &Ui) -> Result<()> {
    let dir = std::env::temp_dir().join(format!("naui 画像の大きさ {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時フォルダを作れない");
    let path = dir.join("40x20.bmp");
    std::fs::write(&path, bmp_solid(40, 20)).expect("画像を書き出せない");
    let path = path.to_str().expect("一時パスが UTF-8 でない").to_string();

    let window = ui.window("画像の大きさ", 300.0, 240.0)?;
    let pane = ui.stack(Orientation::Vertical)?;
    pane.set_sizing(Sizing::fill());
    let image = ui.image(&path)?;
    image.set_sizing(Sizing::fill_width());
    pane.append(&image);
    let scroll = ui.scroll()?;
    scroll.set_child(&pane);
    scroll.set_sizing(Sizing::fill());
    window.set_child(&scroll);

    let host = native::<FrameworkElement>(&image);
    let inner = xaml_image(&image);
    let size = |element: &FrameworkElement| {
        (
            element.ActualWidth().unwrap_or(f64::NAN),
            element.ActualHeight().unwrap_or(f64::NAN),
        )
    };
    let inner_element = inner.cast::<FrameworkElement>().expect("Image は要素");
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        let opened = || size(&host).1 == 20.0;
        pump_until(IMAGE_LOAD_TIMEOUT, opened);
        let viewport = scroll.metrics();
        assert_eq!(
            size(&host),
            (viewport.viewport_width, 20.0),
            "横は Fill、縦は画素の高さ"
        );
        assert_eq!(
            size(&inner_element),
            size(&host),
            "WinUI の Image はホストと同じ大きさ"
        );

        image.set_sizing(Sizing::fill());
        let tall = || size(&host).1 == viewport.viewport_height;
        pump_until(SCROLL_LAYOUT_TIMEOUT, tall);
        assert_eq!(
            size(&host),
            (viewport.viewport_width, viewport.viewport_height),
            "縦も Fill なら表示領域の余りを受け取る"
        );
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            size(&inner_element) == size(&host)
        });
        assert_eq!(
            size(&inner_element),
            size(&host),
            "WinUI の Image はホストの大きさに付いていく"
        );
    }));
    window.close();
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A `Fill` video sits in the space a vertical `Scroll` leaves it, and follows when
/// the window gets shorter, instead of keeping the height its width allows.
///
/// The `MediaPlayerElement` sits on a `Canvas` in the host `Grid` and is given the
/// host's size. No video is loaded (CI has none to play), so the pixel size is not
/// involved; the Gallery's Media page is where a real video was checked. Sizes pass
/// without checking where nothing is laid out (CI).
fn video_fits_the_leftover_and_follows_it(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::MediaPlayerElement;

    let window = ui.window("動画の大きさ", 320.0, 300.0)?;
    let pane = ui.stack(Orientation::Vertical)?;
    pane.set_sizing(Sizing::fill());
    let video = ui.video("")?;
    video.set_sizing(Sizing::fill());
    pane.append(&video);
    pane.append(&ui.label("操作の行")?);
    let scroll = ui.scroll()?;
    scroll.set_child(&pane);
    scroll.set_sizing(Sizing::fill());
    window.set_child(&scroll);

    let host = native::<Grid>(&video);
    let children = host.Children().expect("ホストの子");
    let player = (0..children.Size().expect("ホストの子の数"))
        .filter_map(|index| children.GetAt(index).ok())
        .find_map(|element| element.cast::<XamlCanvas>().ok())
        .and_then(|stage| stage.Children().and_then(|c| c.GetAt(0)).ok())
        .and_then(|element| element.cast::<MediaPlayerElement>().ok())
        .expect("MediaPlayerElement が Canvas に載っていない");
    let host = host.cast::<FrameworkElement>().expect("ホストは要素");
    let player = player.cast::<FrameworkElement>().expect("動画は要素");
    let size = |element: &FrameworkElement| {
        (
            element.ActualWidth().unwrap_or(f64::NAN),
            element.ActualHeight().unwrap_or(f64::NAN),
        )
    };

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        let fits = || {
            let viewport = scroll.metrics();
            let content = native::<FrameworkElement>(&pane)
                .ActualHeight()
                .unwrap_or(f64::NAN);
            (content - viewport.viewport_height).abs() < 0.5
                && size(&player) == size(&host)
                && size(&host).1 > 0.0
        };
        pump_until(SCROLL_LAYOUT_TIMEOUT, fits);
        assert!(fits(), "動画は表示領域の余りに収まる: {:?}", size(&host));
        let tall = size(&host).1;

        window.set_size(320.0, 200.0);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || fits() && size(&host).1 < tall);
        assert!(
            fits() && size(&host).1 < tall,
            "縮めると動画も低くなる: {tall} → {:?}",
            size(&host)
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Puts a scroll view holding tall content into a small window (not shown yet).
fn tall_scroll(
    ui: &Ui,
    rows: usize,
) -> Result<(
    naui_windows::Window,
    naui_windows::Scroll,
    naui_windows::Stack,
)> {
    let window = ui.window("スクロール", 240.0, 160.0)?;
    let pane = ui.stack(Orientation::Vertical)?;
    for i in 0..rows {
        pane.append(&ui.label(&format!("行 {i}"))?);
    }
    let scroll = ui.scroll()?;
    scroll.set_child(&pane);
    scroll.set_sizing(Sizing::fill());
    window.set_child(&scroll);
    Ok((window, scroll, pane))
}

/// Shows the window and pumps messages until the scroll view has an actual size.
///
/// In WinUI 3 on CI, the ScrollViewer gets no template and its actual size stays 0.
/// In that case it returns `false`, and the case passes without checking (it is
/// checked on real machines).
fn show_and_measure(window: &naui_windows::Window, scroll: &naui_windows::Scroll) -> bool {
    window.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        scroll.metrics().viewport_height > 0.0
    });
    let measured = scroll.metrics().viewport_height > 0.0;
    if !measured {
        println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
    }
    measured
}

/// The maximum time to wait for the scroll view to get an actual size.
///
/// It is long because a window opened right after keys moved through the rows of a
/// `ListView` is laid out late, by seconds (see `docs/known-limitations.md`). A case that
/// gives up waiting passes without checking anything.
pub(crate) const SCROLL_LAYOUT_TIMEOUT: Duration = Duration::from_secs(20);

fn scroll_measures_and_moves(ui: &Ui) -> Result<()> {
    let (window, scroll, _pane) = tall_scroll(ui, 40)?;
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        let m = scroll.metrics();
        assert_eq!((m.x, m.y), (0.0, 0.0), "最初は先頭: {m:?}");
        assert!(
            m.content_height > m.viewport_height,
            "はみ出している: {m:?}"
        );

        // `ChangeView` の直後でも、新しい位置を返す。
        scroll.scroll_to(0.0, 30.0);
        assert_eq!(scroll.metrics().y, 30.0);

        scroll.scroll_to_end();
        let end = scroll.metrics();
        assert_eq!(end.y, end.max_y(), "末尾へ: {end:?}");
        assert_eq!(end.distance_to_end(), 0.0);

        scroll.scroll_to(-50.0, 1e9);
        let clamped = scroll.metrics();
        assert_eq!((clamped.x, clamped.y), (0.0, clamped.max_y()));
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A `Scroll` moved to another `Stack` keeps its position, as on the other
/// platforms (where the tests check it). On CI the ScrollViewer gets no size, so this
/// is checked on real machines only.
fn moved_scroll_keeps_its_position(ui: &Ui) -> Result<()> {
    let window = ui.window("移動", 240.0, 320.0)?;
    let root = ui.stack(Orientation::Vertical)?;
    let first = ui.stack(Orientation::Vertical)?;
    let second = ui.stack(Orientation::Vertical)?;
    root.append(&first);
    root.append(&second);
    let pane = ui.stack(Orientation::Vertical)?;
    for i in 0..40 {
        pane.append(&ui.label(&format!("行 {i}"))?);
    }
    let scroll = ui.scroll()?;
    scroll.set_child(&pane);
    scroll.set_sizing(Sizing::fixed(200.0, 100.0));
    first.append(&scroll);
    window.set_child(&root);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        scroll.scroll_to(0.0, 120.0);
        assert_eq!(scroll.metrics().y, 120.0);
        first.remove(0);
        second.append(&scroll);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.metrics().viewport_height > 0.0
        });
        assert_eq!(
            scroll.metrics().y,
            120.0,
            "移してもスクロール位置が残ること"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Calls "append, then scroll to the end", as in a chat, back to back without
/// pumping messages.
fn scroll_to_end_after_appending(ui: &Ui) -> Result<()> {
    let (window, scroll, pane) = tall_scroll(ui, 20)?;
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        if !show_and_measure(&window, &scroll) {
            return Ok(());
        }
        scroll.scroll_to_end();
        let before = scroll.metrics();
        for round in 0..3 {
            // Gallery の「行を足す」と同じく、足す前の位置で追従を決める。
            assert!(
                scroll.metrics().distance_to_end() < 1.0,
                "{round} 回目の前に末尾から外れた"
            );
            for i in 0..10 {
                pane.append(&ui.label(&format!("追加 {round}-{i}"))?);
            }
            scroll.scroll_to_end();
        }
        let after = scroll.metrics();
        assert!(
            after.content_height > before.content_height,
            "中身が伸びている: {before:?} → {after:?}"
        );
        assert_eq!(after.distance_to_end(), 0.0, "{after:?}");
        Ok(())
    }));
    window.close();
    outcome.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn scroll_to_end_before_shown(ui: &Ui) -> Result<()> {
    let (window, scroll, _pane) = tall_scroll(ui, 40)?;
    scroll.scroll_to_end();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        let m = scroll.metrics();
        assert!(m.max_y() > 0.0, "{m:?}");
        assert_eq!(m.distance_to_end(), 0.0, "表示後に末尾にいる: {m:?}");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// `ViewChanged` arrives later, so messages are pumped while waiting.
fn scroll_notifies_only_moves(ui: &Ui) -> Result<()> {
    let (window, scroll, _pane) = tall_scroll(ui, 40)?;
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        let seen = Rc::new(RefCell::new(Vec::new()));
        scroll.on_scroll({
            let seen = seen.clone();
            move |m: naui_core::ScrollMetrics| seen.borrow_mut().push(m.y)
        });
        let settle = || pump_until(Duration::from_millis(300), || false);

        scroll.scroll_to(0.0, 25.0);
        scroll.scroll_to(0.0, 25.0); // 同じ位置へは動かない
        settle();
        assert_eq!(*seen.borrow(), vec![25.0]);

        // 幅だけ変えても、位置が変わらなければ届かない。
        window.set_size(300.0, 160.0);
        settle();
        assert_eq!(*seen.borrow(), vec![25.0]);

        // 通知の中から送った先も、最後の位置として届く。
        seen.borrow_mut().clear();
        scroll.on_scroll({
            let seen = seen.clone();
            let scroll = scroll.clone();
            move |m: naui_core::ScrollMetrics| {
                seen.borrow_mut().push(m.y);
                if m.y == 55.0 {
                    scroll.scroll_to(0.0, 50.0);
                }
            }
        });
        scroll.scroll_to(0.0, 55.0);
        settle();
        assert_eq!(*seen.borrow(), vec![55.0, 50.0]);
        assert_eq!(scroll.metrics().y, 50.0);
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A row is read by its text: the text in it, in order, joined with spaces, as the other
/// backends get from the platform naming a row from its content.
///
/// Unnamed, a `List` / `Table` row (`ListViewItem`) is read as nothing and a `Tree` row
/// (`TreeViewItem`) as "Microsoft.UI.Xaml.Controls.TreeViewNode". A control in a row
/// gives its own name (an unlabeled check box gives none), and a `Tree`'s rows, which
/// WinUI makes and reuses, follow new items. A `Tree` row with no text is read as
/// nothing, and a multiple-selection `Tree`'s rows are named too.
fn rows_are_named_after_their_text(ui: &Ui) -> Result<()> {
    use naui_core::{ListItem, TableColumn, TableRow, TreeItem};
    use naui_windows::ListRow;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{TreeView, TreeViewNode};
    use windows_collections::IVector;

    fn name_of(row: &impl Interface) -> String {
        automation::accessible_name(&row.cast::<UIElement>().expect("UIElement"))
    }
    let names_within = |list: ListView| -> Vec<String> {
        let items = list.Items().expect("行");
        (0..items.Size().expect("行の数"))
            .map(|slot| name_of(&items.GetAt(slot).expect("行")))
            .collect()
    };
    // 木の行 (`TreeViewItem`) は WinUI が作るので、開いている節からたどって引く。
    // 作り直した前の行は使い回しを待って画面の木に残るので、画面の木からは数えない。
    fn tree_rows(tree: &TreeView, nodes: &IVector<TreeViewNode>, names: &mut Vec<String>) {
        for node in nodes {
            let Ok(row) = tree.ContainerFromNode(&node) else {
                continue;
            };
            names.push(name_of(&row));
            if node.IsExpanded().unwrap_or(false) {
                tree_rows(tree, &node.Children().expect("子"), names);
            }
        }
    }

    let window = ui.window("行の読み上げ名", 360.0, 520.0)?;
    let column = ui.stack(Orientation::Vertical)?;
    let list = ui.list()?;
    list.set_items(&[
        ListItem::new("受信箱").detail("未読 3 件"),
        ListItem::new("ごみ箱"),
    ]);
    column.append(&list);
    let widgets = ui.list()?;
    let row = ui.stack(Orientation::Horizontal)?;
    row.append(&ui.checkbox("")?);
    row.append(&ui.label("Wi-Fi")?);
    row.append(&ui.button("設定…")?);
    widgets.set_rows(&[ListRow::new(&row)]);
    column.append(&widgets);
    let tree = ui.tree()?;
    tree.set_items(&[TreeItem::new("src")
        .expanded(true)
        .child(TreeItem::new("main.rs").detail("入口"))]);
    column.append(&tree);
    let table = ui.table()?;
    table.set_columns(&TableColumn::list(["都市", "人口"]));
    table.set_rows(&TableRow::list([["東京", "13,960,000"]]));
    column.append(&table);
    window.set_child(&column);

    let list_names = || names_within(list.native_list_view());
    let widget_names = || names_within(widgets.native_list_view());
    let tree_names = || {
        let view = tree.native_tree_view();
        let mut names = Vec::new();
        tree_rows(&view, &view.RootNodes().expect("根"), &mut names);
        names
    };
    let table_names = || names_within(table.native_list_view());
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        // 名前は行が画面に載ったところ (`Loaded`) で付くので、付くまで回す。
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            list_names() == ["受信箱 未読 3 件", "ごみ箱"]
                && widget_names() == ["Wi-Fi 設定…"]
                && tree_names() == ["src", "main.rs 入口"]
                && table_names() == ["東京 13,960,000"]
        });
        assert_eq!(
            list_names(),
            ["受信箱 未読 3 件", "ごみ箱"],
            "文字だけのリストの行"
        );
        assert_eq!(
            widget_names(),
            ["Wi-Fi 設定…"],
            "ウィジェットを並べたリストの行"
        );
        assert_eq!(tree_names(), ["src", "main.rs 入口"], "木の行");
        assert_eq!(table_names(), ["東京 13,960,000"], "表の行");

        // 作り直した木の行は、新しい項目の名前になる。
        tree.set_items(&[TreeItem::new("docs").detail("説明")]);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || tree_names() == ["docs 説明"]);
        assert_eq!(tree_names(), ["docs 説明"], "作り直した木の行");

        // 文字の無い木の行は、`TreeViewNode` の型名ではなく何も読まない名前になる。
        // (`TreeViewItem` は空の名前を未設定とみなすので、空白だけの名前を付ける。)
        tree.set_items(&[TreeItem::new("docs").detail("説明"), TreeItem::new("")]);
        let trimmed = || -> Vec<String> {
            tree_names()
                .iter()
                .map(|name| name.trim().to_owned())
                .collect()
        };
        pump_until(SCROLL_LAYOUT_TIMEOUT, || trimmed() == ["docs 説明", ""]);
        assert_eq!(trimmed(), ["docs 説明", ""], "文字の無い木の行");

        // 複数選択の木 (`ListView` の行) も、行の文字から名前が付く。
        tree.set_selection_mode(naui_core::SelectionMode::Multiple);
        let multi_names = || names_within(tree.native_list_view().expect("複数選択の ListView"));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || multi_names() == ["docs 説明", ""]);
        assert_eq!(multi_names(), ["docs 説明", ""], "複数選択の木の行");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The `ListView` has only the rows around the screen, so assistive technology is told
/// each row's place among all the rows and how many there are.
fn table_rows_report_their_place_among_all_rows(ui: &Ui) -> Result<()> {
    use naui_core::TableColumn;
    use naui_windows::TableCells;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;

    let window = ui.window("表の行の位置", 240.0, 160.0)?;
    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    table.set_sizing(Sizing::fill());
    // 組み立てた順の番号。末尾の行数分が、いま `ListView` にある行。
    let fill = |count: usize| {
        table.set_row_builder(count, |_| Ok(TableCells::default()));
    };
    // どの行も位置と全行数を伝えていることを確かめ、行の数と組み立てた先頭の番号を返す。
    let check = |count: usize| {
        let items = table.native_list_view().Items().expect("行");
        let size = items.Size().expect("行の数") as usize;
        let mut first = 0;
        for slot in 0..size {
            let row = items
                .GetAt(slot as u32)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行");
            let position = AutomationProperties::GetPositionInSet(&row).expect("位置") as usize;
            if slot == 0 {
                first = position - 1;
            }
            assert_eq!(position, first + slot + 1, "全行の中の位置であること");
            assert_eq!(
                AutomationProperties::GetSizeOfSet(&row).expect("全行数"),
                count as i32,
                "組み立てた行の数ではなく全行数であること"
            );
        }
        (size, first)
    };
    fill(1000);
    window.set_child(&table);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || check(1000).0 < 200);
        let (size, first) = check(1000);
        if size >= 200 {
            println!("     (表に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        assert_eq!(first, 0, "最初は先頭から組み立てている");

        // 送っても、窓の中の位置にならない。
        table.scroll_to_row(800);
        pump_until(Duration::from_secs(2), || check(1000).1 > 0);
        let (size, first) = check(1000);
        assert!(first > 0, "組み立てる範囲が付いてくること");
        assert!(size < 200, "絞られていること: {size} 行");

        // 行数が変わったら、新しい全行数を伝える。
        fill(500);
        check(500);
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A `Table` with many rows builds only the rows around the screen, and the built
/// range follows scrolling.
///
/// The table's `ScrollViewer` is moved directly (not with `scroll_to_row`, which
/// moves the range itself), so this checks that the range follows `ViewChanged`.
fn table_rows_follow_scrolling(ui: &Ui) -> Result<()> {
    use naui_core::{TableColumn, TableRow};

    let window = ui.window("表のスクロール", 240.0, 160.0)?;
    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    let labels: Vec<String> = (0..1000).map(|i| format!("行 {i}")).collect();
    table.set_rows(&TableRow::list(labels.iter().map(|l| [l.as_str()])));
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = table_scroller(&table);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let body = scroll
            .Content()
            .and_then(|content| content.cast::<StackPanel>())
            .expect("表の本体");
        let top_spacer = body
            .Children()
            .and_then(|children| children.GetAt(0))
            .and_then(|spacer| spacer.cast::<FrameworkElement>())
            .expect("先頭の詰め物");
        let leading = || top_spacer.Height().unwrap_or(0.0);
        assert_eq!(leading(), 0.0, "最初は先頭から組み立てている");

        let target = scroll.ExtentHeight().expect("表の全体の高さ") / 2.0;
        let offset = PropertyValue::CreateDouble(target)
            .and_then(|value| value.cast::<windows::Foundation::IReference<f64>>())
            .expect("送り先");
        scroll
            .ChangeViewWithOptionalAnimation(None, &offset, None, true)
            .expect("表のスクロール");
        pump_until(Duration::from_secs(2), || leading() > 0.0);
        let offset = scroll.VerticalOffset().expect("表の位置");
        assert!(offset > 0.0, "表が送られている");
        assert!(
            leading() > 0.0 && leading() <= offset,
            "組み立てる範囲が表示位置へ付いてくる (詰め物 {}, 位置 {offset})",
            leading()
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The row with the focus stays focused when the window moves and rows are rebuilt,
/// as long as it is still on screen.
fn table_keeps_the_focused_row_across_rebuilds(ui: &Ui) -> Result<()> {
    use naui_core::{TableColumn, TableRow};
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;

    // 窓が動く分 (`ROW_WINDOW_OVERSCAN` の半分) より多くの行が見える高さにする。
    let window = ui.window("表のフォーカス", 240.0, 640.0)?;
    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    let labels: Vec<String> = (0..5_000).map(|i| format!("行 {i}")).collect();
    table.set_rows(&TableRow::list(labels.iter().map(|l| [l.as_str()])));
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let children = native::<Grid>(&table).Children().expect("表の子");
        let scroll = (0..children.Size().expect("表の子の数"))
            .find_map(|i| children.GetAt(i).ok()?.cast::<ScrollViewer>().ok())
            .expect("表の ScrollViewer");
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && table.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 || table.row_height() <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let body = scroll
            .Content()
            .and_then(|content| content.cast::<StackPanel>())
            .expect("表の本体");
        let top_spacer = body
            .Children()
            .and_then(|children| children.GetAt(0))
            .and_then(|spacer| spacer.cast::<FrameworkElement>())
            .expect("先頭の詰め物");
        let items = table.native_list_view().Items().expect("Items");
        let height = table.row_height();
        let first_built = || (top_spacer.Height().unwrap_or(0.0) / height).round() as usize;
        let scroll_to = |row: usize| {
            let offset = PropertyValue::CreateDouble(row as f64 * height)
                .and_then(|value| value.cast::<windows::Foundation::IReference<f64>>())
                .expect("送り先");
            scroll
                .ChangeViewWithOptionalAnimation(None, &offset, None, true)
                .expect("表のスクロール");
        };
        let item = |offset: usize| {
            items
                .GetAt(offset as u32)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行")
        };
        // 窓の中でフォーカスのある行の、全体での番号。
        let focused = || {
            (0..items.Size().expect("行数") as usize).find_map(|offset| {
                let state = item(offset).cast::<Control>().ok()?.FocusState().ok()?;
                (state != FocusState::Unfocused).then_some(first_built() + offset)
            })
        };

        scroll_to(100);
        pump_until(Duration::from_secs(2), || first_built() > 0);
        let visible = (scroll.ViewportHeight().expect("表の高さ") / height) as usize;
        assert!(
            visible > 8,
            "窓を動かしても見えたままにできる高さ: {visible} 行"
        );
        // 見えている範囲の下のほうの行。下へ送っても画面に残る。
        let target = 100 + visible - 1;
        let target_item = item(target - first_built());
        let control = target_item.cast::<Control>().expect("Control");
        pump_until(FOCUS_TIMEOUT, || {
            control.Focus(FocusState::Programmatic).unwrap_or(false)
        });
        assert_eq!(focused(), Some(target), "行にフォーカスを置けること");

        let moved_from = first_built();
        scroll_to(100 + 7);
        pump_until(Duration::from_secs(2), || first_built() != moved_from);
        assert_ne!(first_built(), moved_from, "窓が動いていること");
        assert_eq!(focused(), Some(target), "組み立て直しても同じ行にあること");
        let offset = scroll.VerticalOffset().expect("表の位置");
        assert!(
            (offset - 107.0 * height).abs() <= height,
            "フォーカスを戻しても位置が飛ばないこと: {offset}"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// With single selection, a row off screen must not stay selected next to the row
/// just picked, even with Ctrl held. Multiple selection keeps it.
fn table_single_selection_drops_rows_outside_the_window(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TableColumn, TableRow};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardState, SetKeyboardState, VK_CONTROL,
    };

    let window = ui.window("表の単一選択", 240.0, 160.0)?;
    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    let labels: Vec<String> = (0..5_000).map(|i| format!("行 {i}")).collect();
    table.set_rows(&TableRow::list(labels.iter().map(|l| [l.as_str()])));
    table.set_sizing(Sizing::fill());
    window.set_child(&table);

    // `GetKeyState` はこのスレッドの表を読むので、Ctrl を押した状態を表へ書く。
    let mut keys = [0u8; 256];
    // SAFETY: 配列はこの関数の中で生きており、大きさは 256 バイトで決まっている。
    unsafe { GetKeyboardState(&mut keys) }.expect("キーの状態");
    let released = keys;
    keys[usize::from(VK_CONTROL.0)] |= 0x80;

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || table.row_height() > 0.0);
        let items = table.native_list_view().Items().expect("Items");
        let pick_row_one = || {
            items
                .GetAt(1)
                .and_then(|item| item.cast::<ListViewItem>())
                .and_then(|item| item.SetIsSelected(true))
                .expect("行を選ぶ");
            // 窓に載っていても、通知が同じ呼び出しの中で届くとは限らない。
            pump_until(Duration::from_secs(2), || table.selection().contains(&1));
        };
        // SAFETY: 同上。
        unsafe { SetKeyboardState(&keys) }.expect("Ctrl を押す");

        table.set_selected(4_000);
        pick_row_one();
        assert_eq!(table.selection(), vec![1], "1 行だけになること");

        table.set_selection_mode(SelectionMode::Multiple);
        table.set_selection(&[4_000]);
        pick_row_one();
        assert_eq!(table.selection(), vec![1, 4_000], "足すだけなら残ること");
    }));
    // SAFETY: 同上。
    unsafe { SetKeyboardState(&released) }.expect("Ctrl を離す");
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The preferred languages are `GlobalizationPreferences.Languages`, and a window
/// that receives `WM_SETTINGCHANGE` with `"intl"` has them read again. Other areas
/// and a list that did not change do not reach the closure, and naui's own strings
/// stay as chosen at startup.
fn preferred_languages_follow_settingchange(ui: &Ui) -> Result<()> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SETTINGCHANGE};

    let os = ui.preferred_languages();
    assert!(
        !os.is_empty(),
        "GlobalizationPreferences.Languages が何か返すこと"
    );
    let strings = naui_core::ui_strings();

    let window = ui.window("言語", 320.0, 240.0)?;
    let native = window
        .native_window()
        .cast::<naui_winui3::IWindowNative>()
        .expect("IWindowNative");
    // SAFETY: このウィンドウが生きている間の HWND を UI スレッドで使う。
    let hwnd = unsafe { native.WindowHandle() }.expect("HWND");
    let send = |area: &str| {
        let area: Vec<u16> = area.encode_utf16().chain([0]).collect();
        // SAFETY: area は SendMessageW が戻るまで生きている。
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETTINGCHANGE,
                Some(WPARAM(0)),
                Some(LPARAM(area.as_ptr() as isize)),
            );
        }
    };

    let seen = Rc::new(RefCell::new(Vec::<Vec<String>>::new()));
    let sink = seen.clone();
    ui.on_preferred_languages_change(move |tags| sink.borrow_mut().push(tags.to_vec()));
    let changed = vec!["fr-FR".to_string(), "ja-JP".to_string()];
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        naui_windows::override_preferred_languages_for_test(Some(changed.clone()));
        send("Environment");
        pump_until(Duration::from_millis(300), || !seen.borrow().is_empty());
        assert!(seen.borrow().is_empty(), "intl 以外では読み直さない");

        send("intl");
        pump_until(Duration::from_secs(2), || !seen.borrow().is_empty());
        assert_eq!(seen.borrow().as_slice(), std::slice::from_ref(&changed));
        assert_eq!(ui.preferred_languages(), changed);
        assert!(
            std::ptr::eq(naui_core::ui_strings(), strings),
            "naui の文字列は起動時の言語のまま"
        );

        send("intl");
        pump_until(Duration::from_millis(300), || seen.borrow().len() > 1);
        assert_eq!(seen.borrow().len(), 1, "変わっていなければ呼ばれない");

        naui_windows::override_preferred_languages_for_test(None);
        send("intl");
        pump_until(Duration::from_secs(2), || seen.borrow().len() == 2);
        assert_eq!(seen.borrow().last(), Some(&os));
    }));
    naui_windows::override_preferred_languages_for_test(None);
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Pumps the UI thread's messages until the condition holds or time runs out.
///
/// Image load completion arrives by being queued onto the UI thread's queue from
/// another thread. Cases run inside `OnLaunched`, so without pumping here it would
/// never arrive.
/// What `AppInstance`'s `Activated` hands over from a later launch (on a thread
/// pool thread) crosses to the UI thread: files and URLs reach `on_open`, waiting
/// for it when it is not set yet, and a launch with nothing to open reaches
/// `on_reopen`. The real redirection between two processes needs a packaged or
/// installed app and is checked on a real machine.
fn redirected_activations_reach_the_closures(ui: &Ui) -> Result<()> {
    use naui_core::OpenTarget;

    let file = OpenTarget::File(r"C:\docs\メモ.txt".into());
    let url = OpenTarget::Url("nauitest://item/7".into());
    ui.redirect_activation_for_test(vec![file.clone()]);
    pump_until(Duration::from_millis(300), || false);

    let seen = Rc::new(RefCell::new(Vec::<Vec<OpenTarget>>::new()));
    let sink = seen.clone();
    ui.on_open(move |targets| sink.borrow_mut().push(targets.to_vec()));
    let reopened = Rc::new(Cell::new(0));
    let count = reopened.clone();
    ui.on_reopen(move || count.set(count.get() + 1));
    assert!(seen.borrow().is_empty(), "置いたその場では呼ばない");
    pump_until(Duration::from_secs(5), || !seen.borrow().is_empty());
    assert_eq!(*seen.borrow(), [vec![file]], "置く前に届いた分");

    ui.redirect_activation_for_test(vec![url.clone()]);
    pump_until(Duration::from_secs(5), || seen.borrow().len() == 2);
    assert_eq!(seen.borrow()[1], [url]);

    ui.redirect_activation_for_test(Vec::new());
    pump_until(Duration::from_secs(5), || reopened.get() == 1);
    assert_eq!(reopened.get(), 1);
    assert_eq!(seen.borrow().len(), 2, "何も無い起動は on_open へ来ない");
    Ok(())
}

/// A later launch brings back the window even while it is minimized. WinUI 3's
/// `Window.Visible` is false while the window is minimized, so the window to bring
/// forward cannot be picked by it (it was, and nothing came back).
fn a_redirected_launch_restores_the_minimized_window(ui: &Ui) -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, ShowWindow, SW_MINIMIZE};

    let window = ui.window("最小化からの復帰", 320.0, 240.0)?;
    window.set_child(&ui.label("復帰")?);
    window.show();
    let native = window
        .native_window()
        .cast::<naui_winui3::IWindowNative>()
        .expect("IWindowNative");
    // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
    let hwnd = unsafe { native.WindowHandle() }.expect("HWND");
    // SAFETY: 上の HWND を、UI スレッドから最小化するだけ。
    let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
    // SAFETY: 上の HWND の状態を読むだけ。
    let iconic = || unsafe { IsIconic(hwnd) }.as_bool();
    pump_until(Duration::from_secs(5), iconic);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        assert!(iconic(), "最小化できること");
        ui.on_reopen(|| {});
        ui.redirect_activation_for_test(Vec::new());
        pump_until(Duration::from_secs(5), || !iconic());
        assert!(!iconic(), "別の起動で最小化から戻る");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

pub(crate) fn pump_until(timeout: Duration, mut done: impl FnMut() -> bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    let deadline = std::time::Instant::now() + timeout;
    while !done() && std::time::Instant::now() < deadline {
        let mut message = MSG::default();
        // SAFETY: MSG はこの関数の中で生きており、UI スレッドから呼んでいる。
        unsafe {
            if PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            } else {
                wait_for_message();
            }
        }
    }
}

/// Sleeps until a message comes, for at most 5 ms so the caller can check its condition.
///
/// It must not be a plain sleep: WinUI works through what is queued a message at a time and
/// posts the next one as it handles the last, so each step would cost the whole sleep.
fn wait_for_message() {
    use windows::Win32::UI::WindowsAndMessaging::{
        MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT,
    };

    // SAFETY: 待つハンドルは無く、残りの引数は値だけ。
    unsafe { MsgWaitForMultipleObjectsEx(None, 5, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
}

/// How long nothing may happen for [`settle`] to take the window as settled: a few frames.
const QUIET: Duration = Duration::from_millis(50);

/// A message handled faster than this did nothing. WinUI keeps sending such messages, well
/// over a hundred a second, for as long as a window is shown.
const IDLE_MESSAGE: Duration = Duration::from_micros(100);

/// Handles messages until none has done anything for [`QUIET`], for at most `limit`.
///
/// For letting what was just done take effect. To check that something does *not* happen,
/// wait a fixed time with [`pump_until`] instead: this returns before a late effect.
fn settle(limit: Duration) {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    let deadline = std::time::Instant::now() + limit;
    let mut last = std::time::Instant::now();
    while last.elapsed() < QUIET && std::time::Instant::now() < deadline {
        let mut message = MSG::default();
        // SAFETY: MSG はこの関数の中で生きており、UI スレッドから呼んでいる。
        unsafe {
            if PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                let handling = std::time::Instant::now();
                DispatchMessageW(&message);
                if handling.elapsed() >= IDLE_MESSAGE {
                    last = std::time::Instant::now();
                }
            } else {
                wait_for_message();
            }
        }
    }
}

/// Waits long enough for a late effect to show, before checking that nothing happened.
fn wait_for_late_effects() {
    pump_until(Duration::from_millis(300), || false);
}

/// `assert_eq!` that first gives the two up to a second to become equal, for what real
/// input leads to: it takes effect at once here and later on a slow machine.
macro_rules! assert_eq_soon {
    ($left:expr, $right:expr $(, $($message:tt)+)?) => {{
        pump_until(Duration::from_secs(1), || $left == $right);
        assert_eq!($left, $right $(, $($message)+)?);
    }};
}

/// [`assert_eq_soon`] for a condition.
macro_rules! assert_soon {
    ($condition:expr $(, $($message:tt)+)?) => {{
        pump_until(Duration::from_secs(1), || $condition);
        assert!($condition $(, $($message)+)?);
    }};
}

/// A 2×1 24-bit BMP, red on the left and blue on the right.
///
/// Unlike PNG it has no checksum, so building it by hand does not break it.
fn bmp_2x1() -> Vec<u8> {
    const HEADER: u32 = 14 + 40;
    // 1 行 6 バイトを 4 バイト境界にそろえて 8 バイト。
    const PIXELS: u32 = 8;
    let mut bmp = Vec::new();
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(HEADER + PIXELS).to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&HEADER.to_le_bytes());
    bmp.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER の大きさ
    bmp.extend_from_slice(&2i32.to_le_bytes()); // 幅
    bmp.extend_from_slice(&1i32.to_le_bytes()); // 高さ (正なので下から上)
    bmp.extend_from_slice(&1u16.to_le_bytes()); // プレーン数
    bmp.extend_from_slice(&24u16.to_le_bytes()); // 1 画素のビット数
    bmp.extend_from_slice(&0u32.to_le_bytes()); // 無圧縮
    bmp.extend_from_slice(&PIXELS.to_le_bytes());
    bmp.extend_from_slice(&[0; 16]); // 解像度と色数は使わない
    bmp.extend_from_slice(&[0, 0, 255, 255, 0, 0, 0, 0]); // BGR, BGR, 詰め物
    bmp
}

/// A `Fill` image asks for no size and fits into the viewport's leftover height, even
/// when its pixels are taller than the viewport. Asking for its pixel size, it pushed
/// the content of a vertical `Scroll` out to its own height.
///
/// Messages are pumped until it is laid out; in environments where it never is
/// (CI), the sizes pass without checking.
fn fill_image_does_not_push_a_scroll(ui: &Ui) -> Result<()> {
    let dir = std::env::temp_dir().join(format!("naui 大きな画像 {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時フォルダを作れない");
    let path = dir.join("300x1000.bmp");
    std::fs::write(&path, bmp_solid(300, 1000)).expect("画像を書き出せない");
    let path = path.to_str().expect("一時パスが UTF-8 でない").to_string();

    let window = ui.window("大きな画像", 300.0, 240.0)?;
    let pane = ui.stack(Orientation::Vertical)?;
    pane.set_sizing(Sizing::fill());
    let image = ui.image(&path)?;
    image.set_sizing(Sizing::fill());
    pane.append(&image);
    let scroll = ui.scroll()?;
    scroll.set_child(&pane);
    scroll.set_sizing(Sizing::fill());
    window.set_child(&scroll);

    let host = native::<FrameworkElement>(&image);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        let opened = || {
            xaml_image(&image)
                .Source()
                .ok()
                .and_then(|source| source.cast::<BitmapImage>().ok())
                .and_then(|bitmap| bitmap.PixelHeight().ok())
                .is_some_and(|height| height == 1000)
        };
        pump_until(IMAGE_LOAD_TIMEOUT, opened);
        assert!(opened(), "画像が開くこと");
        let viewport = scroll.metrics().viewport_height;
        let fits = || host.ActualHeight().unwrap_or(f64::NAN) == viewport;
        pump_until(SCROLL_LAYOUT_TIMEOUT, fits);
        let metrics = scroll.metrics();
        assert_eq!(
            metrics.content_height, metrics.viewport_height,
            "中身は表示領域に収まる: {metrics:?}"
        );
        assert_eq!(
            host.ActualHeight().unwrap_or(f64::NAN),
            viewport,
            "画像は表示領域の余りを受け取る"
        );
    }));
    window.close();
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Changing an opened image's height from `Auto` to `Fill` stops asking for its
/// pixel height at once. The host keeps its size until it is measured again, so
/// waiting for `SizeChanged` to drop the pixel height would wait forever, and the
/// image would keep pushing the content of a vertical `Scroll` out.
///
/// Messages are pumped until it is laid out; in environments where it never is
/// (CI), the sizes pass without checking.
fn image_from_auto_to_fill_drops_the_pixel_height(ui: &Ui) -> Result<()> {
    let dir = std::env::temp_dir().join(format!("naui 高さの切り替え {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時フォルダを作れない");
    let path = dir.join("300x1000.bmp");
    std::fs::write(&path, bmp_solid(300, 1000)).expect("画像を書き出せない");
    let path = path.to_str().expect("一時パスが UTF-8 でない").to_string();

    let window = ui.window("高さの切り替え", 300.0, 240.0)?;
    let pane = ui.stack(Orientation::Vertical)?;
    pane.set_sizing(Sizing::fill());
    let image = ui.image(&path)?;
    image.set_sizing(Sizing::fill_width());
    pane.append(&image);
    let scroll = ui.scroll()?;
    scroll.set_child(&pane);
    scroll.set_sizing(Sizing::fill());
    window.set_child(&scroll);

    let host = native::<FrameworkElement>(&image);
    let height = || host.ActualHeight().unwrap_or(f64::NAN);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        pump_until(IMAGE_LOAD_TIMEOUT, || height() == 1000.0);
        assert_eq!(height(), 1000.0, "Auto の高さは画素の高さ");

        image.set_sizing(Sizing::fill());
        let viewport = scroll.metrics().viewport_height;
        pump_until(SCROLL_LAYOUT_TIMEOUT, || height() == viewport);
        assert_eq!(height(), viewport, "Fill にすると表示領域の余りに収まる");
        let metrics = scroll.metrics();
        assert_eq!(
            metrics.content_height, metrics.viewport_height,
            "中身は表示領域に収まる: {metrics:?}"
        );
    }));
    window.close();
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A `Fill` image with a maximum asks for its maximum (the maximum doubles as the
/// size wanted under normal conditions), so in an `Auto` row it keeps that height
/// even when a `Fill` row takes the rest. Asking for nothing on a `Fill` axis, it
/// collapsed to zero there.
///
/// Messages are pumped until it is laid out; in environments where it never is
/// (CI), the sizes pass without checking.
fn capped_fill_image_asks_for_its_maximum(ui: &Ui) -> Result<()> {
    let dir = std::env::temp_dir().join(format!("naui 上限付きの画像 {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時フォルダを作れない");
    let path = dir.join("40x20.bmp");
    std::fs::write(&path, bmp_solid(40, 20)).expect("画像を書き出せない");
    let path = path.to_str().expect("一時パスが UTF-8 でない").to_string();

    let window = ui.window("上限付きの画像", 400.0, 400.0)?;
    let image = ui.image(&path)?;
    image.set_sizing(Sizing::fill().max_height(100.0));
    let rest = ui.stack(Orientation::Vertical)?;
    rest.set_sizing(Sizing::fill());
    let grid = ui.grid()?;
    grid.set_column_track(0, naui_core::Track::FILL);
    grid.set_row_track(0, naui_core::Track::Auto);
    grid.set_row_track(1, naui_core::Track::FILL);
    grid.attach(&image, GridCell::new(0, 0));
    grid.attach(&rest, GridCell::new(0, 1));
    grid.set_sizing(Sizing::fixed(300.0, 300.0));
    let scroll = ui.scroll()?;
    scroll.set_child(&grid);
    scroll.set_sizing(Sizing::fill());
    window.set_child(&scroll);

    let host = native::<FrameworkElement>(&image);
    let rest_element = native::<FrameworkElement>(&rest);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if !show_and_measure(&window, &scroll) {
            return;
        }
        let height = |element: &FrameworkElement| element.ActualHeight().unwrap_or(f64::NAN);
        pump_until(IMAGE_LOAD_TIMEOUT, || height(&host) == 100.0);
        assert_eq!(height(&host), 100.0, "Auto 行でも上限の高さを保つ");
        assert_eq!(height(&rest_element), 200.0, "残りは Fill の行が受け取る");
    }));
    window.close();
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// An uncompressed 24-bit BMP of the given size, all one gray.
fn bmp_solid(width: u32, height: u32) -> Vec<u8> {
    const HEADER: u32 = 14 + 40;
    // 1 行を 4 バイト境界にそろえる。
    let row = (width * 3).div_ceil(4) * 4;
    let pixels = row * height;
    let mut bmp = Vec::new();
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(HEADER + pixels).to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&HEADER.to_le_bytes());
    bmp.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER の大きさ
    bmp.extend_from_slice(&(width as i32).to_le_bytes());
    bmp.extend_from_slice(&(height as i32).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes()); // プレーン数
    bmp.extend_from_slice(&24u16.to_le_bytes()); // 1 画素のビット数
    bmp.extend_from_slice(&0u32.to_le_bytes()); // 無圧縮
    bmp.extend_from_slice(&pixels.to_le_bytes());
    bmp.extend_from_slice(&[0; 16]); // 解像度と色数は使わない
    bmp.resize(bmp.len() + pixels as usize, 0x80);
    bmp
}

fn set_visible_maps_to_visibility(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Visibility;

    let button = ui.button("t")?;
    assert!(button.is_visible(), "既定は表示");
    button.set_visible(false);
    assert!(!button.is_visible());
    assert_eq!(
        button.native_element().Visibility().expect("Visibility"),
        Visibility::Collapsed,
        "場所も取らない Collapsed にする"
    );
    button.set_visible(true);
    assert!(button.is_visible());
    assert_eq!(
        button.native_element().Visibility().expect("Visibility"),
        Visibility::Visible
    );
    Ok(())
}

fn tooltip_maps_to_tool_tip_service(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::ToolTipService;
    use naui_winui3::Microsoft::UI::Xaml::DependencyObject;

    let button = ui.button("保存")?;
    let object = button
        .native_element()
        .cast::<DependencyObject>()
        .expect("DependencyObject");
    button.set_tooltip(Some("変更を保存します"));
    let tip = ToolTipService::GetToolTip(&object)
        .expect("ToolTip")
        .cast::<IPropertyValue>()
        .and_then(|value| value.GetString())
        .expect("文字列の ToolTip");
    assert_eq!(tip.to_string(), "変更を保存します");

    button.set_tooltip(None);
    let cleared = ToolTipService::GetToolTip(&object)
        .ok()
        .and_then(|value| value.cast::<IPropertyValue>().ok())
        .and_then(|value| value.GetString().ok());
    assert_eq!(cleared, None, "None で外れる");
    Ok(())
}

/// There is no public API for triggering double-taps or context menu requests, so
/// this checks that rows can be rebuilt with the receivers attached and that they are
/// not called by selection operations (actual delivery is checked on real machines).
fn list_accepts_row_activate_and_context_menu(ui: &Ui) -> Result<()> {
    use naui_core::ListItem;

    let list = ui.list()?;
    let activated = Rc::new(RefCell::new(Vec::new()));
    let menus = Rc::new(RefCell::new(Vec::new()));
    list.on_row_activate({
        let activated = activated.clone();
        move |index| activated.borrow_mut().push(index)
    });
    list.on_context_menu({
        let menus = menus.clone();
        move |index, at: Point| menus.borrow_mut().push((index, at))
    });
    // 受け口を付けたあとでも行を作り直せる (行ごとの購読が付き直る)。
    list.set_items(&[
        ListItem::new("札幌"),
        ListItem::new("東京").detail("13,960,000 人"),
        ListItem::new("大阪").enabled(false),
    ]);
    let items = list
        .native_list_view()
        .Items()
        .expect("Items")
        .Size()
        .expect("Size");
    assert_eq!(items, 3);
    list.set_items(&[ListItem::new("那覇")]);
    assert_eq!(list.len(), 1);

    // 選択は起動でも文脈メニューでもない。
    list.select(0);
    assert_eq!(list.selection(), vec![0]);
    assert!(activated.borrow().is_empty());
    assert!(menus.borrow().is_empty());

    // 差し替えられる。
    list.on_row_activate(|_| {});
    list.on_context_menu(|_, _| {});
    Ok(())
}

/// The first text inside a XAML element, looking through panels, borders and content
/// controls.
fn first_text(element: &windows_core::IInspectable) -> Option<String> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::{ContentControl, Panel};

    if let Ok(text) = element.cast::<TextBlock>() {
        return text.Text().ok().map(|text| text.to_string());
    }
    if let Ok(content) = element.cast::<ContentControl>() {
        return first_text(&content.Content().ok()?);
    }
    if let Ok(border) = element.cast::<Border>() {
        return first_text(&border.Child().ok()?.cast().ok()?);
    }
    let children = element.cast::<Panel>().ok()?.Children().ok()?;
    (0..children.Size().ok()?).find_map(|i| first_text(&children.GetAt(i).ok()?.cast().ok()?))
}

/// The text of each row the `ListView` has now.
fn list_texts(list: &naui_windows::List) -> Vec<String> {
    let items = list.native_list_view().Items().expect("Items");
    (0..items.Size().expect("Size"))
        .map(|slot| first_text(&items.GetAt(slot).expect("行")).unwrap_or_default())
        .collect()
}

/// `drag_rows` moves the rows like the user's drop: the rows and the selection move,
/// `on_reorder` is told, `on_select` is not. Reordering is `ListView`'s own.
fn list_drag_rows_moves_rows_and_selection(ui: &Ui) -> Result<()> {
    use naui_core::{ListItem, RowMove, SelectionMode};

    let list = ui.list()?;
    list.set_items(&[
        ListItem::new("東京"),
        ListItem::new("大阪"),
        ListItem::new("札幌"),
        ListItem::new("那覇").enabled(false),
        ListItem::new("福岡"),
    ]);
    list.set_selection_mode(SelectionMode::Multiple);
    let moves: Rc<RefCell<Vec<RowMove>>> = Rc::default();
    list.on_reorder({
        let moves = moves.clone();
        move |moved| moves.borrow_mut().push(moved.clone())
    });
    let selections = Rc::new(Cell::new(0));
    list.on_select({
        let selections = selections.clone();
        move |_| selections.set(selections.get() + 1)
    });
    let native = list.native_list_view();

    // 並べ替えを許すまでは、ドラッグは何もしない。
    assert!(!list.is_reorderable());
    assert!(!native.CanReorderItems().expect("CanReorderItems"));
    list.drag_rows(&[0], 3);
    assert!(moves.borrow().is_empty());

    list.set_reorderable(true);
    assert!(list.is_reorderable());
    assert!(native.CanReorderItems().expect("CanReorderItems"));
    assert!(native.CanDragItems().expect("CanDragItems"));
    // AllowDrop は自分の行を運んでいる間だけ (ファイルのドラッグで行の隙間を開かない)。
    assert!(!native.AllowDrop().expect("AllowDrop"));
    list.set_selection(&[0, 2]);
    list.drag_rows(&[0, 2], 5);
    assert_eq!(list_texts(&list), ["大阪", "那覇", "福岡", "東京", "札幌"]);
    assert_eq!(*moves.borrow(), vec![RowMove::new([0, 2], 5)]);
    assert_eq!(list.selection(), vec![3, 4], "選択は動いた行についていく");
    let items = native.Items().expect("Items");
    let shown: Vec<bool> = (0..items.Size().expect("Size"))
        .map(|slot| {
            items
                .GetAt(slot)
                .and_then(|row| row.cast::<ListViewItem>())
                .and_then(|row| row.IsSelected())
                .expect("IsSelected")
        })
        .collect();
    assert_eq!(
        shown,
        [false, false, false, true, true],
        "ListView の選択も動いた行に付く"
    );
    assert_eq!(
        selections.get(),
        0,
        "選ばれている行は同じなので on_select は来ない"
    );

    // 選べない行はつかめない。ほかの行といっしょでも、その行だけ残る。
    list.drag_rows(&[1], 0);
    assert_eq!(moves.borrow().len(), 1, "選べない行だけなら何も起きない");
    list.drag_rows(&[1, 4], 0);
    assert_eq!(list_texts(&list), ["札幌", "大阪", "那覇", "福岡", "東京"]);
    assert_eq!(moves.borrow()[1], RowMove::new([4], 0));
    assert_eq!(list.selection(), vec![0, 4]);

    // 自分の場所へ落としても通知しない。
    list.drag_rows(&[1], 2);
    assert_eq!(moves.borrow().len(), 2);

    // move_rows は通知せず、並べ替えを許していなくても動かす。
    list.set_reorderable(false);
    assert!(!native.CanReorderItems().expect("CanReorderItems"));
    assert!(!native.CanDragItems().expect("CanDragItems"));
    list.move_rows(&RowMove::new([0], 5));
    assert_eq!(list_texts(&list), ["大阪", "那覇", "福岡", "東京", "札幌"]);
    assert_eq!(list.selection(), vec![3, 4]);
    assert_eq!(moves.borrow().len(), 2);
    assert_eq!(selections.get(), 0);
    Ok(())
}

/// A row dragged with the real mouse goes through `ListView`'s own reordering:
/// `DragItemsStarting` takes the row, the drop moves the `ListViewItem`s, and
/// `DragItemsCompleted` moves naui's rows the same way and tells the app.
fn list_reorder_by_a_real_drag(ui: &Ui) -> Result<()> {
    use naui_core::RowMove;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{
        DragItemsCompletedEventArgs, DragItemsStartingEventHandler, ListViewBase,
    };
    use std::sync::Mutex;
    use windows::Foundation::TypedEventHandler;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

    with_shown_list_for_input(ui, 8, |hwnd, list| {
        let moves: Rc<RefCell<Vec<RowMove>>> = Rc::default();
        list.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        list.set_reorderable(true);
        // `ListView` のドラッグの出来事も見ておく (落ちたときにどこで止まったか分かる)。
        let events: Arc<Mutex<Vec<String>>> = Arc::default();
        let native = list.native_list_view();
        let starting = DragItemsStartingEventHandler::new({
            let events = events.clone();
            move |_, args| {
                if let Some(args) = args.as_ref() {
                    let count = args.Items().and_then(|items| items.Size()).unwrap_or(0);
                    let cancel = args.Cancel().unwrap_or(false);
                    events
                        .lock()
                        .unwrap()
                        .push(format!("starting items={count} cancel={cancel}"));
                }
                Ok(())
            }
        });
        native
            .DragItemsStarting(&starting)
            .expect("DragItemsStarting");
        let completed = TypedEventHandler::new({
            let events = events.clone();
            move |_: windows_core::Ref<'_, ListViewBase>,
                  args: windows_core::Ref<'_, DragItemsCompletedEventArgs>| {
                let result = args.as_ref().and_then(|args| args.DropResult().ok());
                events.lock().unwrap().push(format!("completed {result:?}"));
                Ok(())
            }
        });
        native
            .DragItemsCompleted(&completed)
            .expect("DragItemsCompleted");

        // 動かす前に、つかむ所と落とす所を決めておく (ドラッグの間は行がずれる)。
        let from = row_screen_point(hwnd, list, 0, 40.0, 0.5)?;
        let to = row_screen_point(hwnd, list, 3, 40.0, 0.8)?;
        // SAFETY: 引数は値だけ。
        let _ = unsafe { SetCursorPos(from.x, from.y) };
        pump_until(Duration::from_millis(150), || false);
        send_input(mouse_move_to(from));
        send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
        // 本物のマウスの移動として少しずつ運ぶ。初めの数歩でドラッグが始まる。
        const STEPS: i32 = 16;
        for step in 1..=STEPS {
            let at = POINT {
                x: from.x + (to.x - from.x) * step / STEPS,
                y: from.y + (to.y - from.y) * step / STEPS,
            };
            send_input(mouse_move_to(at));
        }
        pump_until(Duration::from_millis(300), || false);
        send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
        pump_until(Duration::from_secs(3), || !moves.borrow().is_empty());
        let events = events.lock().unwrap().clone();
        println!("     (本物のマウスでドラッグした: {events:?})");
        // ほかの実際の入力のケースと同じく、入力が届かない環境では確かめずに通す。
        // ドラッグが始まったのに並べ替わらないときは落とす。
        if moves.borrow().is_empty() && !events.iter().any(|event| event.starts_with("starting")) {
            println!("     (ドラッグが始まらない環境なので、確かめずに通す)");
            return None;
        }
        let moves = moves.borrow();
        assert_eq!(
            moves.len(),
            1,
            "ドロップで 1 回だけ並べ替わる: {moves:?} / ListView の出来事 {events:?} / 行 {:?}",
            list_texts(list)
        );
        assert_eq!(moves[0].rows, vec![0], "つかんだ行だけが動く");
        assert!(
            (3..=5).contains(&moves[0].to),
            "下の行の間へ入る: {:?}",
            moves[0]
        );
        let mut expected: Vec<String> = (0..8).map(|index| format!("行 {index}")).collect();
        moves[0].apply(&mut expected);
        assert_eq!(
            list_texts(list),
            expected,
            "ListView の行も naui の並びと同じ"
        );
        assert!(
            list.selection().is_empty(),
            "選んでいなかったので選択は空のまま"
        );
        assert!(
            !native.AllowDrop().expect("AllowDrop"),
            "ドロップを受けるのは行を運んでいる間だけ"
        );
        Some(())
    })
}

/// The rows and the gap of each drop on a list.
type RowDrops = Rc<RefCell<Vec<(Vec<usize>, usize)>>>;

/// `set_row_drag` gives the rows data, which goes to `on_row_drop` of another list or
/// `on_drop` of the nearest widget that accepts it. The rows stay where they are.
fn rows_are_dropped_on_other_widgets(ui: &Ui) -> Result<()> {
    use naui_core::{DragData, ListItem, SelectionMode};

    let root = ui.stack(Orientation::Vertical)?;
    let (from, to) = (ui.list()?, ui.list()?);
    let (label, field) = (ui.label("ごみ箱")?, ui.text_input("")?);
    root.append(&from);
    root.append(&to);
    root.append(&label);
    root.append(&field);
    from.set_items(&[
        ListItem::new("東京"),
        ListItem::new("大阪"),
        ListItem::new("那覇").enabled(false),
    ]);
    to.set_items(&ListItem::list(["札幌", "仙台"]));
    from.set_selection_mode(SelectionMode::Multiple);

    let native = from.native_list_view();
    assert!(!native.CanDragItems().expect("CanDragItems"));
    from.set_row_drag(|rows| {
        (rows != [1]).then(|| DragData::new().text("行").value(rows.to_vec()))
    });
    assert!(native.CanDragItems().expect("CanDragItems"));
    assert!(!native.CanReorderItems().expect("CanReorderItems"));
    assert!(from.row_drag_data(&[1]).is_none(), "アプリが断った行");
    assert!(from.row_drag_data(&[2]).is_none(), "選べない行");
    let data = from.row_drag_data(&[2, 0]).expect("データ");
    assert_eq!(data.get::<Vec<usize>>(), Some(&vec![0]));

    assert!(!to.drop_data_at(&data, 1), "受け口が無ければ断る");
    let drops: RowDrops = Rc::default();
    to.on_row_drop(|_, gap| gap > 0, {
        let drops = drops.clone();
        move |data, gap| {
            let rows = data.get::<Vec<usize>>().cloned().unwrap_or_default();
            drops.borrow_mut().push((rows, gap));
        }
    });
    assert!(!to.drop_data_at(&data, 0));
    assert!(to.drop_data_at(&data, 9));
    assert_eq!(*drops.borrow(), [(vec![0], 2)], "行の数より先は末尾");
    assert_eq!(list_texts(&from).len(), 3, "行を動かすのはアプリの仕事");

    let outside = Rc::new(Cell::new(0));
    root.on_drop(|data| data.get::<Vec<usize>>().is_some(), {
        let outside = outside.clone();
        move |_| outside.set(outside.get() + 1)
    });
    assert!(label.drop_data(&data), "祖先が受ける");
    assert_eq!(outside.get(), 1);
    assert!(!label.drop_data(&DragData::new()), "断られたら false");
    assert!(!field.drop_data(&data), "入力欄には文字として入る");
    label.on_drop(|_| true, |_| {});
    assert!(label.drop_data(&data));
    assert_eq!(outside.get(), 1, "内側が先に受ける");
    Ok(())
}

/// The texts of the items the `TreeView` shows, collapsed branches left out.
fn tree_view_texts(tree: &naui_windows::Tree) -> Vec<String> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::TreeViewNode;
    use windows_collections::IVector;

    fn collect(nodes: &IVector<TreeViewNode>, texts: &mut Vec<String>) {
        for index in 0..nodes.Size().expect("Size") {
            let node = nodes.GetAt(index).expect("節");
            texts.push(first_text(&node.Content().expect("Content")).unwrap_or_default());
            if node.IsExpanded().expect("IsExpanded") {
                collect(&node.Children().expect("Children"), texts);
            }
        }
    }
    let mut texts = Vec::new();
    let roots = tree.native_tree_view().RootNodes().expect("RootNodes");
    collect(&roots, &mut texts);
    texts
}

/// `drag_items` moves the items like the user's drop: what is below them, the selection
/// and the expansion go along, and `on_reorder` is told. `TreeView`'s own reordering
/// stays off.
fn tree_drag_items_moves_items_and_their_state(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem, TreeMove, TreePosition};

    let tree = ui.tree()?;
    tree.set_items(&[
        TreeItem::new("src")
            .expanded(true)
            .children(TreeItem::list(["main.rs", "lib.rs"])),
        TreeItem::new("docs").child("README"),
        TreeItem::new("empty"),
    ]);
    let moves: Rc<RefCell<Vec<TreeMove>>> = Rc::default();
    tree.on_reorder({
        let moves = moves.clone();
        move |moved| moves.borrow_mut().push(moved.clone())
    });
    let selections = Rc::new(Cell::new(0));
    tree.on_select({
        let selections = selections.clone();
        move |_| selections.set(selections.get() + 1)
    });
    tree.set_selected(&[0, 1]);
    let native = tree.native_tree_view();
    assert!(!native.CanDragItems().expect("CanDragItems"));
    assert!(!native.CanReorderItems().expect("CanReorderItems"));
    let to_docs = TreePosition::new([1], 1);
    tree.drag_items(&[vec![0]], &to_docs);
    assert!(moves.borrow().is_empty(), "許すまでは何もしない");

    tree.set_reorderable(true);
    assert!(native.CanDragItems().expect("CanDragItems"));
    assert!(!native.CanReorderItems().expect("CanReorderItems"));
    tree.drag_items(&[vec![0]], &TreePosition::new([0, 1], 0));
    assert!(moves.borrow().is_empty(), "自分の子孫へは移せない");
    tree.drag_items(&[vec![0]], &to_docs);
    assert_eq!(*moves.borrow(), [TreeMove::new([[0]], to_docs.clone())]);
    assert_eq!(
        tree_view_texts(&tree),
        ["docs", "empty"],
        "閉じた枝の中へ入る"
    );
    assert_eq!(tree.selection(), [vec![0, 1, 1]]);
    tree.set_expanded(&[0], true);
    assert_eq!(
        tree_view_texts(&tree),
        ["docs", "README", "src", "main.rs", "lib.rs", "empty"],
        "開いたまま移る"
    );

    tree.set_reorder_filter(|moved| moved.to.parent != [1]);
    let into_empty = TreePosition::new([1], 0);
    tree.drag_items(&[vec![0, 0]], &into_empty);
    assert_eq!(moves.borrow().len(), 1, "アプリが断った移動はしない");
    tree.move_items(&TreeMove::new([[0, 0]], into_empty));
    assert_eq!(moves.borrow().len(), 1, "move_items は通知しない");
    tree.set_expanded(&[1], true);
    assert_eq!(
        tree_view_texts(&tree),
        ["docs", "src", "main.rs", "lib.rs", "empty", "README"]
    );

    // 複数選択の `ListView` でも同じように動く。
    tree.set_selection_mode(SelectionMode::Multiple);
    let list = tree.native_list_view().expect("ListView");
    assert!(list.CanDragItems().expect("CanDragItems"));
    tree.set_selection(&[vec![0, 0]]);
    tree.drag_items(&[vec![0, 0]], &TreePosition::new([], 0));
    assert_eq!(tree.selection(), [vec![0]]);
    assert_eq!(list.Items().and_then(|items| items.Size()), Ok(6));
    assert_eq!(
        selections.get(),
        0,
        "選ばれている項目は同じなので on_select は来ない"
    );
    Ok(())
}

/// Rows that carry data do not use `ListView`'s own reordering: the window's root takes
/// the drop, and moves the rows or hands the data to `on_row_drop`.
fn rows_with_data_by_a_real_drag(ui: &Ui) -> Result<()> {
    use naui_core::{DragData, RowMove};
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

    with_shown_list_for_input(ui, 8, |hwnd, list| {
        let started = Rc::new(Cell::new(0));
        list.set_row_drag({
            let started = started.clone();
            move |rows| {
                started.set(started.get() + 1);
                Some(DragData::new().value(rows.to_vec()))
            }
        });
        let moves: Rc<RefCell<Vec<RowMove>>> = Rc::default();
        list.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        let drops: RowDrops = Rc::default();
        list.on_row_drop(|_, _| true, {
            let drops = drops.clone();
            move |data, gap| {
                let rows = data.get::<Vec<usize>>().cloned().unwrap_or_default();
                drops.borrow_mut().push((rows, gap));
            }
        });
        // 行 0 を行 3 の下半分まで運ぶ。`None` は位置が取れないとき。
        let drag = |done: &dyn Fn() -> bool| {
            let from = row_screen_point(hwnd, list, 0, 40.0, 0.5)?;
            let to = row_screen_point(hwnd, list, 3, 40.0, 0.8)?;
            // SAFETY: 引数は値だけ。
            let _ = unsafe { SetCursorPos(from.x, from.y) };
            pump_until(Duration::from_millis(150), || false);
            send_input(mouse_move_to(from));
            send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
            const STEPS: i32 = 16;
            for step in 1..=STEPS {
                send_input(mouse_move_to(POINT {
                    x: from.x + (to.x - from.x) * step / STEPS,
                    y: from.y + (to.y - from.y) * step / STEPS,
                }));
            }
            pump_until(Duration::from_millis(300), || false);
            send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
            pump_until(Duration::from_secs(3), done);
            Some(())
        };

        // 並べ替えられないリストでは、自分の行も `on_row_drop` へ届く。
        drag(&|| !drops.borrow().is_empty())?;
        if started.get() == 0 {
            println!("     (ドラッグが始まらない環境なので、確かめずに通す)");
            return None;
        }
        assert_eq!(*drops.borrow(), [(vec![0], 4)]);
        assert!(moves.borrow().is_empty());

        // 並べ替えられるリストでは、行が動いて `on_row_drop` へは来ない。
        list.set_reorderable(true);
        pump_until(Duration::from_millis(500), || false);
        drag(&|| !moves.borrow().is_empty())?;
        assert_eq!(*moves.borrow(), [RowMove::new([0], 4)]);
        assert_eq!(drops.borrow().len(), 1);
        assert_eq!(list_texts(list)[..4], ["行 1", "行 2", "行 3", "行 0"]);
        assert!(
            !list.native_list_view().AllowDrop().expect("AllowDrop"),
            "ListView 自身の並べ替えは使わない"
        );
        Some(())
    })
}

/// Dragging an item of a `Tree`: the mark follows the pointer to the middle of a
/// row, a drop there arrives, and the space between two rows belongs to them, not to the
/// end of the tree.
fn tree_items_by_a_real_drag(ui: &Ui) -> Result<()> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTUP;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    let window = ui.window("ツリーへの実際の入力", 300.0, 320.0)?;
    let tree = ui.tree()?;
    tree.set_items(&naui_core::TreeItem::list(
        (0..6).map(|index| format!("項目 {index}")),
    ));
    tree.set_sizing(Sizing::fill());
    tree.set_reorderable(true);
    window.set_child(&tree);

    let mut pointer = POINT::default();
    // SAFETY: `pointer` はこの関数の中で生きている。
    let _ = unsafe { GetCursorPos(&mut pointer) };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            tree_row_span(&tree, 5).is_some_and(|(_, height)| height > 0.0)
        });
        if tree_row_span(&tree, 5).is_none() {
            println!("     (行が並ばない環境なので、確かめずに通す)");
            return;
        }
        if let Some(hwnd) = bring_to_front(&window) {
            pump_until(Duration::from_millis(500), || false);
            if drag_tree_items(hwnd, &tree).is_none() {
                // 途中でやめたときに、押したままにしない。
                send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
            }
        }
    }));
    // SAFETY: 引数は値だけ。
    let _ = unsafe { SetCursorPos(pointer.x, pointer.y) };
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The top of an element in the window's coordinates, and its height.
fn vertical_span(element: &FrameworkElement) -> Option<(f32, f32)> {
    let top = element
        .TransformToVisual(None)
        .and_then(|to| to.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 }))
        .ok()?;
    Some((top.Y, element.ActualHeight().ok()? as f32))
}

/// [`vertical_span`] of the row of a root item in the `TreeView`.
fn tree_row_span(tree: &naui_windows::Tree, index: u32) -> Option<(f32, f32)> {
    let view = tree.native_tree_view();
    let node = view.RootNodes().ok()?.GetAt(index).ok()?;
    vertical_span(&view.ContainerFromNode(&node).ok()?.cast().ok()?)
}

/// [`vertical_span`] of the mark that shows where a drag lands: the `Border` naui adds to
/// the window's root.
fn drop_mark_span(tree: &naui_windows::Tree) -> Option<(f32, f32)> {
    let root = tree.native_tree_view().XamlRoot().ok()?.Content().ok()?;
    let children = root.cast::<Grid>().ok()?.Children().ok()?;
    let mark = (0..children.Size().ok()?).find_map(|index| {
        let border = children.GetAt(index).ok()?.cast::<Border>().ok()?;
        let framed = border.BorderThickness().ok()?.Left == 2.0;
        (framed && !border.IsHitTestVisible().ok()?).then_some(border)
    })?;
    vertical_span(&mark.cast().ok()?)
}

/// The scenario of [`tree_items_by_a_real_drag`]. `None` when it cannot be checked here.
fn drag_tree_items(
    hwnd: windows::Win32::Foundation::HWND,
    tree: &naui_windows::Tree,
) -> Option<()> {
    use naui_core::{DragData, TreeMove, TreePosition};
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};

    let started = Rc::new(Cell::new(0));
    tree.set_item_drag({
        let started = started.clone();
        move |_| {
            started.set(started.get() + 1);
            Some(DragData::new())
        }
    });
    let moves: Rc<RefCell<Vec<TreeMove>>> = Rc::default();
    tree.on_reorder({
        let moves = moves.clone();
        move |moved| moves.borrow_mut().push(moved.clone())
    });

    // 項目 `item` をつかみ、行 `to` の上端の近くまで運ぶ。そこで印が出るまで待つ。
    let grab = |item, to| {
        let (top, height) = tree_row_span(tree, item)?;
        let from = tree_screen_point(hwnd, top + height / 2.0)?;
        send_input(mouse_move_to(from));
        pump_until(Duration::from_millis(150), || false);
        send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
        let to = tree_screen_point(hwnd, tree_row_span(tree, to)?.0 + 4.0)?;
        const STEPS: i32 = 16;
        for step in 1..=STEPS {
            send_input(mouse_move_to(POINT {
                x: from.x,
                y: from.y + (to.y - from.y) * step / STEPS,
            }));
        }
        // 止まっている間は `DragOver` が来ないので、1 画素ずつ揺らす。
        let mut nudge = 0;
        pump_until(Duration::from_secs(3), || {
            nudge ^= 1;
            send_input(mouse_move_to(POINT {
                x: to.x + nudge,
                y: to.y,
            }));
            drop_mark_span(tree).is_some()
        });
        Some(())
    };
    let release = |count: usize| {
        send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
        pump_until(Duration::from_secs(3), || moves.borrow().len() >= count);
        pump_until(Duration::from_millis(500), || false);
    };

    grab(0, 3)?;
    if started.get() == 0 || drop_mark_span(tree).is_none() {
        println!("     (ドラッグが始まらない環境なので、確かめずに通す)");
        return None;
    }
    // 行 3 の真ん中へ 1 度だけ動かす。印は、行の間の線から行を囲む枠に変わる。
    let (top, height) = tree_row_span(tree, 3)?;
    send_input(mouse_move_to(tree_screen_point(hwnd, top + height / 2.0)?));
    let framed = |span: (f32, f32)| (span.0 - top).abs() < 1.0 && (span.1 - height).abs() < 1.0;
    pump_until(Duration::from_secs(1), || {
        drop_mark_span(tree).is_some_and(framed)
    });
    let mark = drop_mark_span(tree);
    release(1);
    assert!(mark.is_some_and(framed), "枠が出ること: {mark:?}");
    let into = TreeMove::new([[0]], TreePosition::new([3], 0));
    assert_eq!(*moves.borrow(), [into]);

    // 行と行のすき間 (行 2 の下端) は、その間を指す。木の終わりではない。
    grab(0, 3)?;
    let (top, _) = tree_row_span(tree, 3)?;
    send_input(mouse_move_to(tree_screen_point(hwnd, top)?));
    pump_until(Duration::from_millis(200), || false);
    release(2);
    let between = TreeMove::new([[0]], TreePosition::new([], 3));
    assert_eq!(moves.borrow().last(), Some(&between));

    // 下から運んできて、行の真ん中で離す。行 1 は、いまは子が 1 つある項目 3。
    grab(4, 1)?;
    let (top, height) = tree_row_span(tree, 1)?;
    send_input(mouse_move_to(tree_screen_point(hwnd, top + height / 2.0)?));
    pump_until(Duration::from_millis(200), || false);
    release(3);
    let into = TreeMove::new([[4]], TreePosition::new([1], 1));
    assert_eq!(moves.borrow().last(), Some(&into));
    Some(())
}

/// A point in the tree's text at `y` of the window's coordinates, on the screen. `None`
/// if it is not in this process's window.
fn tree_screen_point(
    hwnd: windows::Win32::Foundation::HWND,
    y: f32,
) -> Option<windows::Win32::Foundation::POINT> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, WindowFromPoint};

    // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    let mut point = POINT {
        x: (80.0 * scale) as i32,
        y: (y * scale).round() as i32,
    };
    // SAFETY: `point` はこの関数の中で生きている。
    let _ = unsafe { ClientToScreen(hwnd, &mut point) };
    let mut owner = 0;
    // SAFETY: `owner` はこの関数の中で生きている。
    unsafe { GetWindowThreadProcessId(WindowFromPoint(point), Some(&mut owner)) };
    if !foreground_is_ours() || owner != std::process::id() {
        println!("     (押す位置がテストのウィンドウの上に無いので、押さずに通す)");
        return None;
    }
    Some(point)
}

/// Alt + Shift + Up / Down, `ListView`'s own keyboard reordering, moves naui's rows too:
/// the focused row, with the selection when it is in it, moves one place, the app is
/// told, and the focus stays on the row. Left to `ListView`, only its `Items` would move.
fn list_reorder_by_keyboard(ui: &Ui) -> Result<()> {
    use naui_core::RowMove;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_DOWN, VK_LEFT, VK_MENU, VK_RIGHT, VK_SHIFT, VK_UP,
    };

    with_shown_list_for_input(ui, 8, |hwnd, list| {
        let moves: Rc<RefCell<Vec<RowMove>>> = Rc::default();
        list.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        list.set_reorderable(true);
        let mut expected: Vec<String> = (0..8).map(|index| format!("行 {index}")).collect();
        let reorder = [VK_MENU, VK_SHIFT];

        first_click_on_list_row(hwnd, list, 2)?;
        press_nav_key(&reorder, VK_DOWN)?;
        pump_until(Duration::from_secs(1), || moves.borrow().len() == 1);
        assert_eq!(moves.borrow()[..], [RowMove::new([2], 4)], "1 つ下へ");
        RowMove::new([2], 4).apply(&mut expected);
        assert_eq_soon!(
            list_texts(list),
            expected,
            "ListView の行も naui の並びと同じ"
        );
        assert_eq_soon!(list.selection(), vec![3], "選択は動いた行についていく");
        assert_eq_soon!(
            focused_list_row(list),
            Some(3),
            "フォーカスは動いた行に残る"
        );

        // フォーカスが残っているので、続けて動かせる。
        press_nav_key(&reorder, VK_UP)?;
        press_nav_key(&reorder, VK_UP)?;
        pump_until(Duration::from_secs(1), || moves.borrow().len() == 3);
        assert_eq!(
            moves.borrow()[1..],
            [RowMove::new([3], 2), RowMove::new([2], 1)],
            "1 つずつ上へ"
        );
        RowMove::new([3], 2).apply(&mut expected);
        RowMove::new([2], 1).apply(&mut expected);
        assert_eq_soon!(list_texts(list), expected);
        assert_eq_soon!(list.selection(), vec![1]);
        assert_eq_soon!(focused_list_row(list), Some(1));

        // 選んだ行の上では、ドラッグと同じく選択ごと動く。
        click_list_row_expecting(hwnd, list, 5, &[VK_CONTROL], &[1, 5], "Ctrl で足す")?;
        press_nav_key(&reorder, VK_UP)?;
        pump_until(Duration::from_secs(1), || moves.borrow().len() == 4);
        assert_eq!(moves.borrow()[3], RowMove::new([1, 5], 4), "選択ごと上へ");
        RowMove::new([1, 5], 4).apply(&mut expected);
        assert_eq_soon!(list_texts(list), expected);
        assert_eq_soon!(list.selection(), vec![3, 4]);
        assert_eq_soon!(focused_list_row(list), Some(4));

        // 先頭より上へは動かず、`ListView` も行を動かさない。
        click_list_row_expecting(hwnd, list, 0, &[], &[0], "先頭の行")?;
        press_nav_key(&reorder, VK_UP)?;
        wait_for_late_effects();
        assert_eq!(moves.borrow().len(), 4, "先頭では何も起きない");
        assert_eq!(list_texts(list), expected);

        // 左右は `ListView` なら並べ替えるが、naui は上下だけ。行は食い違わない。
        click_list_row_expecting(hwnd, list, 2, &[], &[2], "左右を試す行")?;
        press_nav_key(&reorder, VK_LEFT)?;
        press_nav_key(&reorder, VK_RIGHT)?;
        press_nav_key(&reorder, VK_RIGHT)?;
        wait_for_late_effects();
        assert_eq!(moves.borrow().len(), 4, "左右では動かない");
        assert_eq!(list_texts(list), expected, "ListView の行も動かない");
        assert_eq!(list.selection(), vec![2]);
        Some(())
    })
}

/// Rows from a builder move too, with only the rows on screen built: the app moves its
/// data in `on_reorder`, and the rows built afterwards read it.
fn list_reorder_with_row_builder(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;

    const ROWS: usize = 1000;
    let data: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(
        (0..ROWS).map(|index| format!("行 {index}")).collect(),
    ));
    let list = ui.list()?;
    list.set_sizing(Sizing::fixed(240.0, 200.0));
    list.set_row_builder(ROWS, {
        let data = data.clone();
        let ui = ui.clone();
        move |index| Ok(ListRow::new(&ui.label(&data.borrow()[index])?))
    });
    list.on_reorder({
        let data = data.clone();
        move |moved| moved.apply(&mut data.borrow_mut())
    });
    list.set_reorderable(true);
    assert!(
        list_texts(&list).len() < ROWS,
        "画面に出ている行だけを組み立てる"
    );
    list.set_selected(0);
    list.drag_rows(&[0], 2);
    assert_eq!(data.borrow()[..3], ["行 1", "行 0", "行 2"]);
    assert_eq!(list_texts(&list)[..3], ["行 1", "行 0", "行 2"]);
    assert_eq!(list.selection(), vec![1], "選択は動いた行についていく");

    // 窓の外へ動かしても、選択は覚えている。
    list.drag_rows(&[1], ROWS);
    assert_eq!(data.borrow()[ROWS - 1], "行 0");
    assert_eq!(list.selection(), vec![ROWS - 1]);
    assert_eq!(list_texts(&list)[..2], ["行 1", "行 2"]);
    Ok(())
}

/// Even before the list has a size, it builds only a foothold, not every row, and the
/// function is asked only for those rows.
fn list_builds_only_the_rows_it_needs(ui: &Ui) -> Result<()> {
    use naui_core::ROW_WINDOW_THRESHOLD;
    use naui_windows::ListRow;

    const ROWS: usize = 100_000;
    const LOCKED: usize = 50_000;
    let built = Rc::new(Cell::new(0usize));
    let list = ui.list()?;
    list.set_row_builder(ROWS, {
        let ui = ui.clone();
        let built = built.clone();
        move |index| {
            built.set(built.get() + 1);
            let row = ListRow::new(&ui.label(&index.to_string())?);
            Ok(row.selectable(index != LOCKED))
        }
    });
    assert_eq!(list.len(), ROWS);
    let items = list
        .native_list_view()
        .Items()
        .expect("Items")
        .Size()
        .expect("Size") as usize;
    assert_eq!(items, ROW_WINDOW_THRESHOLD, "先頭だけを組み立てること");
    assert_eq!(built.get(), ROW_WINDOW_THRESHOLD);

    // 組み立てずに答える関数があれば、画面の外の行も取り除ける。
    list.set_selection(&[LOCKED]);
    assert_eq!(list.selection(), vec![LOCKED], "述語が無ければ選べる扱い");
    list.clear_selection();
    list.set_row_selectable(|index| index != LOCKED);
    list.set_selection(&[LOCKED]);
    assert!(list.selection().is_empty(), "選べない行は取り除かれること");
    assert_eq!(
        built.get(),
        ROW_WINDOW_THRESHOLD,
        "選択のために組み立てない"
    );

    // `refresh` は組み立て直す。行数と選択は残る。
    list.set_selection(&[LOCKED - 1]);
    list.refresh();
    assert_eq!(built.get(), ROW_WINDOW_THRESHOLD * 2);
    assert_eq!(list.selection(), vec![LOCKED - 1]);
    assert_eq!(list.len(), ROWS);

    // 行の高さの指定。
    list.set_row_height(48.0);
    assert_eq!(list.row_height(), 48.0);
    list.set_row_height(0.0);
    assert_eq!(list.row_height(), 0.0, "0 以下で指定を外すこと");

    // 組み立ての中からリストを触っても二重借用にならない。
    let weak = list.downgrade();
    let label_ui = ui.clone();
    list.set_row_builder(3, move |index| {
        let list = weak.upgrade().expect("リストが生きていること");
        assert_eq!(list.len(), 3);
        Ok(ListRow::new(&label_ui.label(&index.to_string())?))
    });
    assert_eq!(list.len(), 3);
    Ok(())
}

/// Moving the window leaves the rows in both ranges alone: the builder is not called for
/// them, and a control inside one keeps the keyboard focus.
fn list_keeps_rows_that_stay_in_the_window(ui: &Ui) -> Result<()> {
    use naui_core::ROW_WINDOW_OVERSCAN;
    use naui_windows::ListRow;
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use std::collections::HashMap;

    const ROWS: usize = 1_000;
    const TARGET: usize = 100;
    let window = ui.window("窓に残る行", 240.0, 160.0)?;
    let list = ui.list()?;
    let inputs: Rc<RefCell<HashMap<usize, naui_windows::TextInput>>> = Rc::default();
    let builds: Rc<RefCell<HashMap<usize, usize>>> = Rc::default();
    {
        let ui = ui.clone();
        let inputs = inputs.clone();
        let builds = builds.clone();
        list.set_row_builder(ROWS, move |index| {
            *builds.borrow_mut().entry(index).or_default() += 1;
            let input = ui.text_input(&format!("行 {index}"))?;
            inputs.borrow_mut().insert(index, input.clone());
            Ok(ListRow::new(&input))
        });
    }
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && list.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        list.scroll_to_row(TARGET);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            inputs.borrow().contains_key(&TARGET)
        });
        let input = inputs.borrow().get(&TARGET).cloned().expect("送った先の行");
        pump_until(FOCUS_TIMEOUT, || input.request_focus());
        let focused = || {
            input
                .native_element()
                .cast::<Control>()
                .and_then(|control| control.FocusState())
                .is_ok_and(|state| state != FocusState::Unfocused)
        };
        if !focused() {
            println!("     (フォーカスを受けられない環境なので、確かめずに通す)");
            return;
        }
        let built = builds.borrow()[&TARGET];

        // 窓が先へ動いても、入力欄の行は窓の中に残っている。
        let next = TARGET + ROW_WINDOW_OVERSCAN;
        list.scroll_to_row(next);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            builds.borrow().contains_key(&next)
        });
        assert!(builds.borrow().contains_key(&next), "窓が動いていること");
        assert!(focused(), "窓が動いても入力欄にフォーカスが残ること");
        assert_eq!(
            builds.borrow()[&TARGET],
            built,
            "残る行は組み立て直さないこと"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The `ScrollViewer` of a list.
fn list_scroller(list: &naui_windows::List) -> ScrollViewer {
    native::<Border>(list)
        .Child()
        .and_then(|child| child.cast::<ScrollViewer>())
        .expect("リストの ScrollViewer")
}

/// The `ScrollViewer` of a table.
fn table_scroller(table: &naui_windows::Table) -> ScrollViewer {
    let children = native::<Grid>(table).Children().expect("表の子");
    (0..children.Size().expect("表の子の数"))
        .find_map(|i| children.GetAt(i).ok()?.cast::<ScrollViewer>().ok())
        .expect("表の ScrollViewer")
}

fn list_rows_follow_scrolling(ui: &Ui) -> Result<()> {
    use naui_core::ListItem;

    let window = ui.window("リストのスクロール", 240.0, 160.0)?;
    let list = ui.list()?;
    let labels: Vec<String> = (0..1000).map(|i| format!("行 {i}")).collect();
    list.set_items(&ListItem::list(labels.iter().map(String::as_str)));
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let body = scroll
            .Content()
            .and_then(|content| content.cast::<StackPanel>())
            .expect("リストの本体");
        let top_spacer = body
            .Children()
            .and_then(|children| children.GetAt(0))
            .and_then(|spacer| spacer.cast::<FrameworkElement>())
            .expect("先頭の詰め物");
        let leading = || top_spacer.Height().unwrap_or(0.0);
        assert_eq!(leading(), 0.0, "最初は先頭から組み立てている");
        let rows = || {
            list.native_list_view()
                .Items()
                .and_then(|items| items.Size())
                .expect("行の数") as usize
        };
        pump_until(SCROLL_LAYOUT_TIMEOUT, || rows() < 200);
        assert!(rows() < 200, "見えている分に絞られること: {} 行", rows());

        list.scroll_to_row(800);
        pump_until(Duration::from_secs(2), || leading() > 0.0);
        let offset = scroll.VerticalOffset().expect("リストの位置");
        assert!(offset > 0.0, "リストが送られている");
        assert!(
            leading() > 0.0 && leading() <= offset,
            "組み立てる範囲が表示位置へ付いてくる (詰め物 {}, 位置 {offset})",
            leading()
        );
        assert!(rows() < 200, "送っても絞られていること: {} 行", rows());
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Replacing the rows from inside the function that builds a row leaves only the new
/// rows, in the new window, however far the build had got.
fn list_builder_can_replace_the_rows(ui: &Ui) -> Result<()> {
    use naui_core::ListItem;
    use naui_windows::ListRow;

    /// What the old builder does when it reaches the row it was waiting for.
    type Replace = Rc<dyn Fn(&naui_windows::List)>;

    const ROWS: usize = 1_000;
    let window = ui.window("行の差し替え", 240.0, 160.0)?;
    let list = ui.list()?;
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    let slot = Rc::new(RefCell::new(None::<Replace>));
    let fill = |list: &naui_windows::List| {
        let weak = list.downgrade();
        let ui = ui.clone();
        let slot = slot.clone();
        list.set_row_builder(ROWS, move |index| {
            // 窓の途中の行で差し替える。
            if index % 7 == 3 {
                let replace = slot.borrow_mut().take();
                if let (Some(replace), Some(list)) = (replace, weak.upgrade()) {
                    replace(&list);
                }
            }
            Ok(ListRow::new(&ui.label(&format!("古い {index}"))?))
        });
    };
    fill(&list);

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let rows = || {
            list.native_list_view()
                .Items()
                .and_then(|items| items.Size())
                .expect("行の数") as usize
        };

        // 別の組み立て関数へ。組み立てられるのは新しい窓の行だけで、1 回ずつ。
        let new_built = Rc::new(RefCell::new(Vec::new()));
        *slot.borrow_mut() = Some(Rc::new({
            let ui = ui.clone();
            let new_built = new_built.clone();
            move |list: &naui_windows::List| {
                let ui = ui.clone();
                let new_built = new_built.clone();
                list.set_row_builder(2_000, move |index| {
                    new_built.borrow_mut().push(index);
                    Ok(ListRow::new(&ui.label(&format!("新しい {index}"))?))
                });
            }
        }));
        list.refresh();
        assert_eq!(list.len(), 2_000);
        assert!(rows() > 0, "行があること");
        assert_eq!(new_built.borrow().first(), Some(&0));
        let built = new_built.borrow().clone();
        assert_eq!(
            built,
            (0..built.len()).collect::<Vec<_>>(),
            "新しい関数は新しい窓の行だけを、1 回ずつ組み立てること"
        );

        // 窓が動く途中に、行の少ない固定の行へ。
        fill(&list);
        list.set_selection(&[1]);
        *slot.borrow_mut() = Some(Rc::new(|list: &naui_windows::List| {
            list.set_items(&ListItem::list(["東京", "大阪", "京都"]));
        }));
        list.scroll_to_row(800);
        pump_until(Duration::from_secs(2), || list.len() == 3 && rows() == 3);
        assert_eq!(list.len(), 3);
        assert_eq!(rows(), 3, "新しい行の数だけになること");
        assert!(list.selection().is_empty(), "選択は外れること");

        // 組み立てるたびに差し替える関数でも止まること。
        fn keep_replacing(list: &naui_windows::List, ui: &Ui) {
            let weak = list.downgrade();
            let ui = ui.clone();
            list.set_row_builder(ROWS, move |index| {
                if let Some(list) = weak.upgrade() {
                    keep_replacing(&list, &ui);
                }
                Ok(ListRow::new(&ui.label(&index.to_string())?))
            });
        }
        keep_replacing(&list, ui);
        assert_eq!(list.len(), ROWS);
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The height set is a minimum. A row that needs more grows, so the spacers must use the
/// real height rather than the one set.
fn list_rows_taller_than_the_height_set_keep_the_window_right(ui: &Ui) -> Result<()> {
    use naui_core::ListItem;

    const ROWS: usize = 1_000;
    let window = ui.window("指定より高い行", 240.0, 160.0)?;
    let list = ui.list()?;
    list.set_row_height(1.0);
    let labels: Vec<String> = (0..ROWS).map(|i| format!("行 {i}")).collect();
    list.set_items(&ListItem::list(labels.iter().map(String::as_str)));
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && list.row_height() > 1.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let height = list.row_height();
        assert!(height > 1.0, "中身に合わせて伸びること: {height}");
        let expected = height * ROWS as f64;
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (scroll.ExtentHeight().unwrap_or(0.0) - expected).abs() < 2.0
        });
        let extent = scroll.ExtentHeight().expect("全体の高さ");
        assert!(
            (extent - expected).abs() < 2.0,
            "スクロールの範囲が実際の高さの全行分であること: {extent} / {expected}"
        );

        // 送った先で高さを変えても、組み立てる範囲が表示位置へ付いてくる。
        let body = scroll
            .Content()
            .and_then(|content| content.cast::<StackPanel>())
            .expect("リストの本体");
        let top_spacer = body
            .Children()
            .and_then(|children| children.GetAt(0))
            .and_then(|spacer| spacer.cast::<FrameworkElement>())
            .expect("先頭の詰め物");
        let leading = || top_spacer.Height().unwrap_or(0.0);
        list.scroll_to_row(800);
        pump_until(Duration::from_secs(2), || leading() > 0.0);
        list.set_row_height(height * 2.0);
        pump_until(Duration::from_secs(2), || {
            leading() <= scroll.VerticalOffset().unwrap_or(0.0)
        });
        let offset = scroll.VerticalOffset().expect("リストの位置");
        assert!(
            leading() <= offset,
            "高さを変えても行が画面にあること (詰め物 {}, 位置 {offset})",
            leading()
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// An `Auto` height is as tall as all the rows, so every row is built at its own height.
/// Only a height the app limited makes the list build what is on screen.
fn list_auto_height_builds_every_row(ui: &Ui) -> Result<()> {
    use naui_core::{ListItem, ROW_WINDOW_THRESHOLD};

    const ROWS: usize = 300;
    let items: Vec<ListItem> = (0..ROWS)
        .map(|index| match index % 2 {
            0 => ListItem::new(format!("行 {index}")),
            _ => ListItem::new(format!("行 {index}")).detail("補助の文字"),
        })
        .collect();
    let window = ui.window("Auto の高さのリスト", 240.0, 160.0)?;
    let list = ui.list()?;
    list.set_items(&items);
    window.set_child(&list);
    let rows = || {
        list.native_list_view()
            .Items()
            .and_then(|items| items.Size())
            .expect("行の数") as usize
    };
    assert_eq!(
        rows(),
        ROW_WINDOW_THRESHOLD,
        "大きさが分かるまでは先頭だけを組み立てる"
    );
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && rows() == ROWS
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        assert_eq!(rows(), ROWS, "Auto の高さでは全行を組み立てること");
        let height = |index: u32| {
            list.native_list_view()
                .Items()
                .and_then(|items| items.GetAt(index))
                .and_then(|item| item.cast::<ListViewItem>())
                .and_then(|item| item.ActualHeight())
                .expect("行の高さ")
        };
        pump_until(Duration::from_secs(2), || {
            height(0) > 0.0 && height(1) > height(0)
        });
        assert!(
            height(0) > 0.0 && height(1) > height(0),
            "行ごとの高さのままであること: {} / {}",
            height(0),
            height(1)
        );

        // 指定を付けると絞り、外すと全行へ戻る。実際の大きさが変わらなくても追従する。
        list.set_sizing(Sizing::fill());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || rows() < ROW_WINDOW_THRESHOLD);
        assert!(rows() < ROW_WINDOW_THRESHOLD, "絞られること: {} 行", rows());
        list.set_sizing(Sizing::AUTO);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || rows() == ROWS);
        assert_eq!(rows(), ROWS, "指定を外すと全行へ戻ること");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The `ListView` has only the rows around the screen, so assistive technology is told
/// each row's place among all the rows and how many there are.
fn list_rows_report_their_place_among_all_rows(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;

    let window = ui.window("リストの行の位置", 240.0, 160.0)?;
    let list = ui.list()?;
    list.set_sizing(Sizing::fill());
    let fill = |count: usize| {
        let ui = ui.clone();
        list.set_row_builder(count, move |index| {
            Ok(ListRow::new(&ui.label(&format!("行 {index}"))?))
        });
    };
    // 行の番号は中の文字から読む。窓に残る行は組み立て直さないので、組み立てた順の
    // 記録からは、いま `ListView` にある行が分からない。
    let index_of = |row: &ListViewItem| {
        row.Content()
            .and_then(|content| content.cast::<Grid>())
            .and_then(|host| host.Children())
            .and_then(|children| children.GetAt(0))
            .and_then(|label| label.cast::<TextBlock>())
            .and_then(|label| label.Text())
            .expect("行の文字")
            .to_string()
            .trim_start_matches("行 ")
            .parse::<usize>()
            .expect("行の番号")
    };
    // どの行も位置と全行数を伝えていることを確かめ、行の数と先頭の番号を返す。
    let check = |count: usize| {
        let items = list.native_list_view().Items().expect("行");
        let size = items.Size().expect("行の数") as usize;
        let mut first = 0;
        for slot in 0..size {
            let row = items
                .GetAt(slot as u32)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行");
            let index = index_of(&row);
            if slot == 0 {
                first = index;
            }
            assert_eq!(index, first + slot, "番号の順に並んでいること");
            assert_eq!(
                AutomationProperties::GetPositionInSet(&row).expect("位置"),
                index as i32 + 1,
                "全行の中の位置であること"
            );
            assert_eq!(
                AutomationProperties::GetSizeOfSet(&row).expect("全行数"),
                count as i32,
                "組み立てた行の数ではなく全行数であること"
            );
        }
        (size, first)
    };
    fill(1000);
    window.set_child(&list);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let (_, first) = check(1000);
        assert_eq!(first, 0, "最初は先頭から組み立てている");

        // 送っても、窓の中の位置にならない。
        list.scroll_to_row(800);
        pump_until(Duration::from_secs(2), || check(1000).1 > 0);
        let (size, first) = check(1000);
        assert!(first > 0, "組み立てる範囲が付いてくること");
        assert!(size < 200, "絞られていること: {size} 行");

        // 行数が変わったら、新しい全行数を伝える。
        fill(500);
        check(500);
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The selection is held by naui, so it covers rows the `ListView` does not have.
fn list_keeps_the_selection_outside_the_window(ui: &Ui) -> Result<()> {
    use naui_core::{ListItem, SelectionMode};

    const ROWS: usize = 5_000;
    let labels: Vec<String> = (0..ROWS).map(|i| format!("行 {i}")).collect();
    let window = ui.window("窓の外の選択", 240.0, 160.0)?;
    let list = ui.list()?;
    list.set_selection_mode(SelectionMode::Multiple);
    list.set_items(&ListItem::list(labels.iter().map(String::as_str)));
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    let seen = Rc::new(RefCell::new(Vec::new()));
    list.on_select({
        let seen = seen.clone();
        move |indices| seen.borrow_mut().push(indices.to_vec())
    });

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // `ListViewItem` の `IsSelected` の変更が `SelectionChanged` になるのは、
        // `ListView` が表示されてから。
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let items = list.native_list_view().Items().expect("Items");
        let item = |index: u32| {
            items
                .GetAt(index)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行")
        };

        // まだ組み立てていない行も選べる。組み立ててある行は `ListView` でも選ばれる。
        list.set_selection(&[1, 4_000]);
        assert_eq!(list.selection(), vec![1, 4_000]);
        assert!(item(1).IsSelected().expect("IsSelected"));
        assert!(!item(0).IsSelected().expect("IsSelected"));
        assert!(seen.borrow().is_empty(), "通知しない経路であること");

        // ネイティブ側で選ばれると、窓の外の扱いは修飾キーで決まる (ここでは押されていない)。
        item(0).SetIsSelected(true).expect("SetIsSelected");
        pump_until(Duration::from_secs(2), || !seen.borrow().is_empty());
        assert_eq!(seen.borrow().last(), Some(&vec![0, 1]));
        assert_eq!(list.selection(), vec![0, 1], "選び直しは窓の外を落とすこと");

        // 通知する経路も同じ。
        list.select_many(&[2, 4_500]);
        assert_eq!(list.selection(), vec![2, 4_500]);
        assert_eq!(seen.borrow().last(), Some(&vec![2, 4_500]));

        // 単一選択では 1 行だけ。
        list.set_selection_mode(SelectionMode::Single);
        assert!(list.selection().is_empty());
        list.set_selected(4_500);
        assert_eq!(list.selection(), vec![4_500]);
        let before = seen.borrow().len();
        item(0).SetIsSelected(true).expect("SetIsSelected");
        pump_until(Duration::from_secs(2), || seen.borrow().len() > before);
        assert_eq!(list.selection(), vec![0], "窓の外の行を残さないこと");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Multiple selection in a `Tree` swaps the `TreeView` for a `ListView` with Ctrl /
/// Shift selection (`TreeView`'s own multiple selection selects a branch's
/// descendants too). Items inside a collapsed branch stay selected, and come back
/// selected when it is expanded.
fn tree_multiple_selection_uses_a_list_view(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem};
    use naui_winui3::Microsoft::UI::Xaml::Controls::ListViewSelectionMode;

    let window = ui.window("ツリーの複数選択", 300.0, 320.0)?;
    let tree = ui.tree()?;
    tree.set_items(&[
        TreeItem::new("src").children([TreeItem::new("main.rs"), TreeItem::new("lib.rs")]),
        TreeItem::new("docs").child(TreeItem::new("guide").child(TreeItem::new("intro.md"))),
        TreeItem::new("target")
            .enabled(false)
            .child(TreeItem::new("debug")),
    ]);
    tree.set_sizing(Sizing::fill());
    window.set_child(&tree);
    let seen = Rc::new(RefCell::new(Vec::<Vec<usize>>::new()));
    tree.on_select({
        let seen = seen.clone();
        move |path| seen.borrow_mut().push(path.to_vec())
    });

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let frame = tree.native_element().cast::<Border>().expect("枠は Border");
        let child = || frame.Child().expect("枠の中身");
        assert!(tree.native_list_view().is_none(), "単一選択の間は作らない");
        assert!(child()
            .cast::<naui_winui3::Microsoft::UI::Xaml::Controls::TreeView>()
            .is_ok());

        tree.set_selection_mode(SelectionMode::Multiple);
        assert_eq!(tree.selection_mode(), SelectionMode::Multiple);
        let list = tree.native_list_view().expect("複数選択の ListView");
        assert!(
            child().cast::<ListView>().is_ok(),
            "枠の中身が ListView に替わる"
        );
        assert_eq!(
            list.SelectionMode().expect("SelectionMode"),
            ListViewSelectionMode::Extended,
            "Ctrl / Shift で選ぶ形"
        );
        let items = list.Items().expect("Items");
        let count = || items.Size().expect("Size");
        let row = |index: u32| {
            items
                .GetAt(index)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行")
        };
        assert_eq!(count(), 3, "閉じた枝の中の行は ListView に入れない");

        // 閉じた枝の中も、祖先を開いて選ぶ。選べない項目と無いパスは落とす。
        tree.set_selection(&[vec![1, 0, 0], vec![0, 1], vec![2, 0], vec![9]]);
        assert_eq!(tree.selection(), vec![vec![0, 1], vec![1, 0, 0]]);
        // 行は 0 src, 1 main.rs, 2 lib.rs, 3 docs, 4 guide, 5 intro.md, 6 target。
        assert_eq!(count(), 7);
        let picked = || -> Vec<u32> {
            (0..count())
                .filter(|&index| row(index).IsSelected().unwrap_or(false))
                .collect()
        };
        assert_eq!(picked(), vec![2, 5], "ListView の行も選ばれる");

        // 段は左の余白で付ける。枝の山形は開閉で向きが変わる。
        let line = |index: u32| {
            row(index)
                .Content()
                .and_then(|content| content.cast::<Grid>())
                .expect("行の中身は Grid")
        };
        assert_eq!(line(5).Padding().expect("Padding").Left, 32.0, "2 段下がる");
        let glyph = |index: u32| {
            line(index)
                .Children()
                .and_then(|children| children.GetAt(0))
                .and_then(|child| child.cast::<XamlButton>())
                .and_then(|button| button.Content())
                .and_then(|content| {
                    content.cast::<naui_winui3::Microsoft::UI::Xaml::Controls::FontIcon>()
                })
                .and_then(|icon| icon.Glyph())
                .expect("山形")
                .to_string()
        };
        assert_eq!(glyph(3), "\u{E70D}", "開いた枝は下向き");
        // 山形は TreeViewItem の ExpandCollapseChevron と同じ大きさ (字形 8、12 × 12)。
        let chevron = line(3)
            .Children()
            .and_then(|children| children.GetAt(0))
            .and_then(|child| child.cast::<XamlButton>())
            .and_then(|button| button.Content())
            .and_then(|content| {
                content.cast::<naui_winui3::Microsoft::UI::Xaml::Controls::FontIcon>()
            })
            .expect("山形の字");
        assert_eq!(chevron.FontSize().expect("FontSize"), 8.0);
        assert_eq!(chevron.Width().expect("Width"), 12.0);

        // 枝を閉じても中の選択は覚えていて、開き直すと戻る。通知はしない。
        tree.collapse(&[1]);
        assert_eq!(count(), 5);
        assert_eq!(glyph(3), "\u{E76C}", "閉じた枝は横向き");
        assert_eq!(tree.selection(), vec![vec![0, 1], vec![1, 0, 0]]);
        tree.expand(&[1]);
        assert_eq!(count(), 7);
        assert_eq!(picked(), vec![2, 5], "開き直すと選択が戻る");
        assert!(
            seen.borrow().is_empty(),
            "set_selection と開閉は選択を通知しない"
        );

        // ここからは画面に載った ListView の振る舞い。
        window.show();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            list.IsLoaded().unwrap_or(false) && list.ActualHeight().unwrap_or(0.0) > 0.0
        });
        if list.ActualHeight().unwrap_or(0.0) <= 0.0 {
            println!(
                "     (ListView が画面に載らない環境なので、ネイティブ側の選択は確かめずに通す)"
            );
            return;
        }
        pump_until(Duration::from_millis(300), || false);
        assert_eq!(picked(), vec![2, 5], "載ったあとも選ばれて見える");

        // ListView 側で選ぶと (ここでは修飾キーが押されていない)、選び直しなので
        // 隠れた選択は落ちる。
        tree.collapse(&[1]);
        row(1).SetIsSelected(true).expect("SetIsSelected");
        pump_until(Duration::from_secs(2), || !seen.borrow().is_empty());
        assert_eq!(tree.selection(), vec![vec![0, 0], vec![0, 1]]);
        assert_eq!(
            seen.borrow().last(),
            Some(&vec![0, 0]),
            "先頭の 1 つを通知する"
        );

        // 落とした隠れた選択は、枝を開き直しても戻らない。抜いた行に残った
        // IsSelected を、入れ直したときに ListView が選択として拾わないこと。
        let notified = seen.borrow().len();
        tree.expand(&[1]);
        pump_until(Duration::from_millis(500), || false);
        assert_eq!(
            tree.selection(),
            vec![vec![0, 0], vec![0, 1]],
            "intro.md は選ばれていない"
        );
        assert_eq!(picked(), vec![1, 2], "ListView でも intro.md は外れている");
        assert_eq!(seen.borrow().len(), notified, "開いただけでは通知しない");

        // 覚えている隠れた選択は、画面の上で閉じて開き直しても選ばれて見える。
        tree.set_selection(&[vec![0, 0], vec![1, 0, 0]]);
        pump_until(Duration::from_millis(300), || false);
        tree.collapse(&[1]);
        pump_until(Duration::from_millis(300), || false);
        tree.expand(&[1]);
        pump_until(Duration::from_millis(500), || false);
        assert_eq!(tree.selection(), vec![vec![0, 0], vec![1, 0, 0]]);
        assert_eq!(picked(), vec![1, 5], "開き直した intro.md も選ばれて見える");
        assert_eq!(
            seen.borrow().len(),
            notified,
            "開閉と set_selection は通知しない"
        );
        tree.set_selection(&[vec![0, 0], vec![0, 1]]);
        tree.collapse(&[1]);

        // すべて選んでも、選べない項目は外れる。
        list.SelectAll().expect("SelectAll");
        pump_until(Duration::from_secs(2), || tree.selection().len() > 2);
        assert_eq!(
            tree.selection(),
            vec![vec![0], vec![0, 0], vec![0, 1], vec![1]]
        );
        pump_until(Duration::from_millis(300), || false);
        assert!(
            !row(4).IsSelected().unwrap_or(true),
            "target は ListView でも外れる"
        );

        // 単一選択に戻すと TreeView が戻り、選択は外れる。
        let before = seen.borrow().len();
        tree.set_selection_mode(SelectionMode::Single);
        assert!(child()
            .cast::<naui_winui3::Microsoft::UI::Xaml::Controls::TreeView>()
            .is_ok());
        assert!(tree.selection().is_empty());
        assert_eq!(seen.borrow().len(), before, "切り替えは通知しない");
        tree.set_selection(&[vec![1], vec![0, 1]]);
        assert_eq!(
            tree.selection(),
            vec![vec![0, 1]],
            "単一選択では先頭の 1 つだけ"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// `Tree::set_rows` puts each widget in its row, in the `TreeView` and in the multiple
/// selection `ListView` alike. Paths, selection and expansion work as for text items,
/// and an item that cannot be selected is not dimmed. Switching the selection mode
/// moves the widgets to the new surface's rows without an exception (an element can be
/// in only one parent, so the old rows let go first), and `set_items` goes back to text
/// and lets go of the widgets.
fn tree_rows_hold_widgets(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem};
    use naui_windows::TreeRow;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{Panel, TreeViewNode};
    use windows_collections::IVector;
    use windows_core::{IInspectable, IUnknown};

    fn key<T: Interface>(object: &T) -> usize {
        object
            .cast::<IUnknown>()
            .map_or(0, |unknown| Interface::as_raw(&unknown) as usize)
    }
    /// The first child of a row's holder (a `Panel`), by identity. `None` if the
    /// content is not a panel or is empty.
    fn held(content: Option<IInspectable>) -> Option<usize> {
        let children = content?.cast::<Panel>().ok()?.Children().ok()?;
        if children.Size().ok()? == 0 {
            return None;
        }
        children.GetAt(0).ok().map(|child| key(&child))
    }
    /// What each node's row holds, depth-first (the inside of a branch has
    /// nodes once it has been expanded).
    fn node_widgets(nodes: &IVector<TreeViewNode>, out: &mut Vec<Option<usize>>) {
        for node in nodes {
            out.push(held(node.Content().ok()));
            node_widgets(&node.Children().expect("子"), out);
        }
    }

    let tree = ui.tree()?;
    let src = ui.label("src")?;
    let main = ui.checkbox("main.rs")?;
    let lib = ui.button("lib.rs")?;
    let docs = ui.label("docs")?;
    let guide = ui.text_input("guide")?;
    let widgets: Vec<usize> = [
        src.native_element(),
        main.native_element(),
        lib.native_element(),
        docs.native_element(),
        guide.native_element(),
    ]
    .iter()
    .map(key)
    .collect();
    let rows = [
        TreeRow::new(&src)
            .expanded(true)
            .children([TreeRow::new(&main), TreeRow::new(&lib)]),
        TreeRow::new(&docs)
            .selectable(false)
            .child(TreeRow::new(&guide)),
    ];
    assert!(rows[0].is_expanded() && !rows[1].is_selectable() && !rows[1].is_leaf());
    tree.set_rows(&rows);
    let in_nodes = || {
        let mut out = Vec::new();
        node_widgets(&tree.native_tree_view().RootNodes().expect("根"), &mut out);
        out
    };
    let all: Vec<Option<usize>> = widgets.iter().copied().map(Some).collect();
    assert_eq!(tree.len(), 5, "子孫も数える");
    let shut = all[..4].to_vec();
    assert_eq!(
        in_nodes(),
        shut,
        "節の行にウィジェットが入る (閉じた枝の中はまだ作らない)"
    );
    assert!(tree.is_expanded(&[0]), "TreeRow::expanded が効く");
    assert!(!tree.is_expanded(&[1]));

    // 選べない項目も淡くしない (行の受け皿にもウィジェットにも透明度を書かない)。
    let docs_node = tree
        .native_tree_view()
        .RootNodes()
        .and_then(|roots| roots.GetAt(1))
        .expect("docs の節");
    let holder = docs_node
        .Content()
        .and_then(|content| content.cast::<UIElement>())
        .expect("docs の受け皿");
    assert_eq!(
        holder.Opacity().expect("Opacity"),
        1.0,
        "受け皿は淡くしない"
    );
    assert_eq!(
        docs.native_element().Opacity().expect("Opacity"),
        1.0,
        "ウィジェットは淡くしない"
    );

    // 選択と開閉は文字の項目と同じ。選べない項目とその子孫は選べない。
    let seen = Rc::new(RefCell::new(Vec::<Vec<usize>>::new()));
    tree.on_select({
        let seen = seen.clone();
        move |path| seen.borrow_mut().push(path.to_vec())
    });
    let expanded = Rc::new(RefCell::new(Vec::<(Vec<usize>, bool)>::new()));
    tree.on_expand({
        let expanded = expanded.clone();
        move |path, open| expanded.borrow_mut().push((path.to_vec(), open))
    });
    tree.set_selected(&[0, 1]);
    assert_eq!(tree.selected(), Some(vec![0, 1]));
    tree.set_selected(&[1]);
    assert_eq!(tree.selected(), None, "選べない項目は選べない");
    tree.set_selected(&[1, 0]);
    assert_eq!(tree.selected(), None, "選べない項目の子孫も選べない");
    assert!(seen.borrow().is_empty(), "set_selected は通知しない");
    tree.select(&[0, 0]);
    assert_eq!(seen.borrow().last(), Some(&vec![0, 0]), "select は通知する");
    tree.expand(&[1]);
    assert!(tree.is_expanded(&[1]));
    assert_eq!(in_nodes(), all, "開いた枝の中の行にも入る");
    tree.collapse(&[1]);
    assert!(!tree.is_expanded(&[1]));
    assert_eq!(
        *expanded.borrow(),
        vec![(vec![1], true), (vec![1], false)],
        "開閉を 1 回ずつ通知する"
    );

    // 行の中のボタンを押しても、項目は選ばれない (UI オートメーションの Invoke)。
    let clicked = Rc::new(Cell::new(0));
    lib.on_click({
        let clicked = clicked.clone();
        move || clicked.set(clicked.get() + 1)
    });
    let notified = seen.borrow().len();
    automation::invoke(&lib.native_element());
    pump_until(Duration::from_millis(300), || false);
    assert_eq!(clicked.get(), 1, "行の中のボタンが押せる");
    assert_eq!(
        tree.selected(),
        Some(vec![0, 0]),
        "ボタンでは選択が変わらない"
    );
    assert_eq!(seen.borrow().len(), notified);

    // 複数選択へ切り替えると、ウィジェットは ListView の行へ移り、節の行は空になる。
    let row_widgets = || -> Vec<Option<usize>> {
        let Some(list) = tree.native_list_view() else {
            return Vec::new();
        };
        let items = list.Items().expect("Items");
        (0..items.Size().expect("Size"))
            .map(|index| {
                let line = items
                    .GetAt(index)
                    .and_then(|item| item.cast::<ListViewItem>())
                    .and_then(|item| item.Content())
                    .and_then(|content| content.cast::<Grid>())
                    .expect("行の中身は Grid");
                let holder = line
                    .Children()
                    .and_then(|children| children.GetAt(1))
                    .ok()
                    .and_then(|holder| holder.cast::<IInspectable>().ok());
                held(holder)
            })
            .collect()
    };
    for round in 0..2 {
        tree.set_selection_mode(SelectionMode::Multiple);
        // 0 src, 1 main.rs, 2 lib.rs, 3 docs (閉じている)。
        assert_eq!(
            row_widgets(),
            all[..4].to_vec(),
            "{round} 回目: 複数選択の行にウィジェットが入る"
        );
        assert!(
            in_nodes().iter().all(Option::is_none),
            "{round} 回目: 節の行はウィジェットを手放す"
        );
        tree.set_selection(&[vec![0, 0], vec![0, 1], vec![1], vec![1, 0]]);
        assert_eq!(
            tree.selection(),
            vec![vec![0, 0], vec![0, 1]],
            "{round} 回目: 選べない項目とその子孫は落とす"
        );
        tree.expand(&[1]);
        assert_eq!(row_widgets(), all, "{round} 回目: 開いた枝の行にも入る");
        tree.collapse(&[1]);

        tree.set_selection_mode(SelectionMode::Single);
        assert_eq!(
            in_nodes(),
            shut,
            "{round} 回目: 単一選択へ戻すと節の行へ戻る"
        );
        assert_eq!(
            row_widgets(),
            vec![None; 4],
            "{round} 回目: 複数選択の行はウィジェットを手放す"
        );
        tree.set_selected(&[0, 1]);
        assert_eq!(tree.selected(), Some(vec![0, 1]));
    }

    // set_items で文字へ戻すと、ウィジェットを手放す。ほかの親へ入れられる。
    let free = |what: &str| {
        let stack = ui.stack(Orientation::Vertical).expect("Stack");
        stack.append(&src);
        stack.append(&guide);
        assert_eq!(stack.len(), 2, "{what}: ウィジェットを手放す");
        stack.clear();
    };
    tree.set_items(&[TreeItem::new("a").child(TreeItem::new("b"))]);
    assert_eq!(tree.len(), 2);
    let texts = in_nodes();
    assert_eq!(texts.len(), 1, "閉じた枝の中の節は作らない");
    assert!(
        texts.iter().flatten().all(|held| !widgets.contains(held)),
        "文字の項目に戻る"
    );
    free("単一選択の set_items");

    tree.set_rows(&rows);
    assert_eq!(in_nodes(), shut, "文字の後でもう一度渡せる");
    tree.set_selection_mode(SelectionMode::Multiple);
    tree.set_items(&[TreeItem::new("a"), TreeItem::new("b")]);
    let texts = row_widgets();
    assert_eq!(texts.len(), 2);
    assert!(
        texts.iter().flatten().all(|held| !widgets.contains(held)),
        "複数選択でも文字の項目に戻る"
    );
    free("複数選択の set_items");
    tree.set_selection_mode(SelectionMode::Single);
    free("単一選択へ戻したあと");
    Ok(())
}

/// Multiple selection in a `Tree` covers the rows that are not on screen yet.
/// `ListViewItem.IsSelected` of such a row does not say whether the `ListView` has it
/// selected, so what naui reports and what it writes back both go by the `ListView`'s
/// own selection.
fn tree_multiple_selection_covers_rows_off_the_screen(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem};

    // 根 100 件、それぞれに子 100 件。画面の外に選べない項目を 1 つ置く。
    const EVERY: usize = 10_100;
    let blocked = vec![60, 50];
    let items: Vec<TreeItem> = (0..100)
        .map(|folder| {
            TreeItem::new(format!("{folder}"))
                .expanded(true)
                .children((0..100).map(|file| {
                    TreeItem::new(format!("{folder}-{file}"))
                        .enabled([folder, file] != blocked.as_slice())
                }))
        })
        .collect();
    let window = ui.window("大きなツリーの複数選択", 300.0, 320.0)?;
    let tree = ui.tree()?;
    tree.set_sizing(Sizing::fill());
    tree.set_selection_mode(SelectionMode::Multiple);
    tree.set_items(&items);
    window.set_child(&tree);
    let seen = Rc::new(RefCell::new(Vec::<Vec<usize>>::new()));
    tree.on_select({
        let seen = seen.clone();
        move |path| seen.borrow_mut().push(path.to_vec())
    });
    tree.set_selection(&[vec![90, 5]]);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let list = tree.native_list_view().expect("複数選択の ListView");
        let rows = list.Items().expect("Items");
        let scroll = FlatTree(tree.clone()).scroller();
        let offset = || scroll.VerticalOffset().expect("位置");
        // `ListView` が選んだ行を見せに動くなら、次のレイアウトで動く。
        let stays = |at: f64, what: &str| {
            pump_until(Duration::from_millis(500), || false);
            assert!((offset() - at).abs() < 1.0, "{what}: {at} → {}", offset());
        };
        // 全部開いた木なので、行の番号はパスから決まる。
        let row = |path: &[usize]| {
            let index = path[0] * 101 + path.get(1).map_or(0, |file| file + 1);
            rows.GetAt(index as u32)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行")
        };
        let on_screen = |path: &[usize]| {
            row(path).IsLoaded().unwrap_or(false) && row(path).ActualHeight().unwrap_or(0.0) > 0.0
        };
        let show = |path: &[usize]| {
            tree.scroll_to_item(path);
            pump_until(SCROLL_LAYOUT_TIMEOUT, || on_screen(path));
            pump_until(Duration::from_millis(300), || false);
        };
        let marked = |path: &[usize]| row(path).IsSelected().expect("IsSelected");
        let native = || {
            let picked = list.SelectedItems().expect("SelectedItems");
            picked.Size().expect("Size") as usize
        };
        // 先頭の行が無いだけなら、表示が動いたということなので、通さずに落とす。
        pump_until(SCROLL_LAYOUT_TIMEOUT, || on_screen(&[0, 1]));
        if list.ActualHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ListView が画面に載らない環境なので、確かめずに通す)");
            return;
        }
        assert!(!on_screen(&[60, 49]), "遠くの行は画面に無い");

        // 画面に載る前に選んだ、画面の外の行。選んだだけでは送らない。
        stays(0.0, "載る前の選択");
        assert_eq!(native(), 1, "載る前に選んだ行が ListView でも選ばれている");
        assert_eq!(tree.selection(), [vec![90, 5]]);
        tree.set_selection(&[]);
        assert_eq!(native(), 0);
        tree.set_selection(&[vec![80, 5]]);
        stays(0.0, "空からの選択");
        assert_eq!(native(), 1);
        tree.collapse(&[80]);
        assert_eq!(native(), 0, "閉じた枝の中は ListView に無い");
        tree.expand(&[80]);
        stays(0.0, "選んだ行だけのある枝を開く");
        assert_eq!(native(), 1);
        assert_eq!(tree.selection(), [vec![80, 5]]);
        assert!(seen.borrow().is_empty(), "コードからの操作は通知しない");

        // すべて選ぶと、画面の外の行も選ばれる。選べない項目は、画面の外でも外れる。
        list.SelectAll().expect("SelectAll");
        pump_until(Duration::from_secs(2), || !seen.borrow().is_empty());
        pump_until(Duration::from_millis(300), || false);
        let selection = tree.selection();
        assert_eq!(selection.len(), EVERY - 1, "全部から選べない項目を引いた数");
        assert!(!selection.contains(&blocked));
        assert_eq!(*seen.borrow(), [vec![0]], "通知は 1 回");
        assert_eq!(native(), EVERY - 1, "ListView の選択も同じ");
        show(&blocked);
        assert!(marked(&[60, 49]), "送った先の行も選ばれて見える");
        assert!(!marked(&blocked), "選べない行は選ばれて見えない");
        assert_eq!(tree.selection().len(), EVERY - 1, "送っても変わらない");

        // 大量に選んだまま枝を全部閉じて開いても、選択は変わらない。
        tree.collapse_all();
        pump_until(Duration::from_millis(300), || false);
        assert_eq!(native(), 100, "根だけが残る");
        tree.expand_all();
        pump_until(Duration::from_millis(300), || false);
        assert_eq!(native(), EVERY - 1);
        assert_eq!(tree.selection(), selection);
        assert_eq!(seen.borrow().len(), 1, "開閉は通知しない");
        show(&blocked);
        assert!(marked(&[60, 49]));
        assert!(!marked(&blocked), "選べない行は外れたまま");

        // コードからの選び直しは、いま画面に無い行の選択も外す。
        let at = offset();
        tree.set_selection(&[vec![0, 1], vec![90, 5]]);
        stays(at, "全部からの選び直し");
        assert_eq!(native(), 2, "残りは ListView でも外れる");
        show(&[90, 5]);
        assert!(marked(&[90, 5]), "画面に無かった行も選ばれて見える");
        assert!(!marked(&[90, 4]));
        show(&[0, 0]);
        assert!(marked(&[0, 1]));
        assert!(!marked(&[0, 0]));

        // 画面の行だけを足しても、画面に無い行の選択は残る。
        row(&[0, 3]).SetIsSelected(true).expect("SetIsSelected");
        pump_until(Duration::from_secs(2), || seen.borrow().len() > 1);
        let picked = [vec![0, 1], vec![0, 3], vec![90, 5]];
        assert_eq!(tree.selection(), picked);

        // 閉じた枝の中の選択は、画面に無い枝でも覚えていて、開くと戻る。
        let notified = seen.borrow().len();
        tree.collapse(&[90]);
        pump_until(Duration::from_millis(300), || false);
        assert_eq!(tree.selection(), picked, "閉じても覚えている");
        assert_eq!(native(), 2);
        tree.expand(&[90]);
        pump_until(Duration::from_millis(300), || false);
        assert_eq!(tree.selection(), picked);
        assert_eq!(native(), 3, "開くと ListView にも戻る");
        assert_eq!(seen.borrow().len(), notified, "開閉は通知しない");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Lets the real-input helpers for rows work on a `Tree` in multiple selection that has
/// only root items, so that a path is a row.
struct FlatTree(naui_windows::Tree);

impl RowsForInput for FlatTree {
    fn list_view(&self) -> ListView {
        self.0.native_list_view().expect("複数選択の ListView")
    }
    fn scroller(&self) -> ScrollViewer {
        use naui_winui3::Microsoft::UI::Xaml::DependencyObject;
        use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;

        fn find(object: &DependencyObject) -> Option<ScrollViewer> {
            let count = VisualTreeHelper::GetChildrenCount(object).ok()?;
            (0..count).find_map(|index| {
                let child = VisualTreeHelper::GetChild(object, index).ok()?;
                child.cast::<ScrollViewer>().ok().or_else(|| find(&child))
            })
        }
        let list = self.list_view().cast().expect("DependencyObject");
        // `ListView` のテンプレートは、画面に載ってから作られる。
        pump_until(SCROLL_LAYOUT_TIMEOUT, || find(&list).is_some());
        find(&list).expect("ツリーの ScrollViewer")
    }
    fn row_height(&self) -> f64 {
        built_list_row(self, 0).map_or(0.0, |row| row.ActualHeight().unwrap_or(0.0))
    }
    fn selection(&self) -> Vec<usize> {
        self.0.selection().iter().map(|path| path[0]).collect()
    }
    fn set_selection(&self, indices: &[usize]) {
        let paths: Vec<Vec<usize>> = indices.iter().map(|&index| vec![index]).collect();
        self.0.set_selection(&paths);
    }
    fn scroll_to_row(&self, index: usize) {
        self.0.scroll_to_item(&[index]);
    }
    fn on_select(&self, mut f: impl FnMut(&[usize]) + 'static) {
        self.0.on_select(move |path| f(path));
    }
    fn refresh(&self) {
        self.0.refresh();
    }
}

/// End, Shift with a click far away and Ctrl + A select rows of a `Tree` that have not
/// been on screen, and naui reports them.
fn tree_keys_and_shift_select_rows_off_the_screen(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem};
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_END, VK_HOME, VK_SHIFT};

    const ROWS: usize = 300;
    const BLOCKED: usize = 150;
    let selectable = |from: usize, to: usize| -> Vec<usize> {
        (from..=to).filter(|&index| index != BLOCKED).collect()
    };
    let window = ui.window("ツリーへの実際の入力", 300.0, 240.0)?;
    let tree = ui.tree()?;
    tree.set_selection_mode(SelectionMode::Multiple);
    let items: Vec<TreeItem> = (0..ROWS)
        .map(|index| TreeItem::new(format!("行 {index}")).enabled(index != BLOCKED))
        .collect();
    tree.set_items(&items);
    tree.set_sizing(Sizing::fill());
    window.set_child(&tree);
    run_shown_for_input(&window, &FlatTree(tree), |hwnd, tree| {
        let seen: Rc<RefCell<Vec<Vec<usize>>>> = Rc::default();
        {
            let seen = seen.clone();
            tree.on_select(move |path: &[usize]| seen.borrow_mut().push(path.to_vec()));
        }
        let go_to = |index: usize| {
            scroll_to_row_and_settle(tree, index);
        };

        first_click_on_list_row(hwnd, tree, 2)?;
        seen.borrow_mut().clear();
        press_nav_key(&[], VK_END)?;
        pump_until(Duration::from_secs(1), || tree.selection() == [ROWS - 1]);
        assert_eq!(tree.selection(), [ROWS - 1], "End の選択");
        assert_eq!(*seen.borrow(), [vec![ROWS - 1]], "End の通知");
        assert_eq!(focused_list_row(tree), Some(ROWS - 1), "End のフォーカス");
        press_nav_key(&[], VK_HOME)?;
        pump_until(Duration::from_secs(1), || tree.selection() == [0]);
        assert_eq!(tree.selection(), [0], "Home の選択");
        assert_eq!(seen.borrow().last(), Some(&vec![0]), "Home の通知");

        // 間の行は一度も画面に出ていない。選べない行は範囲から外れる。
        go_to(2);
        click_list_row_expecting(hwnd, tree, 2, &[], &[2], "範囲の起点")?;
        go_to(ROWS - 20);
        let range = selectable(2, ROWS - 20);
        click_list_row_expecting(hwnd, tree, ROWS - 20, &[VK_SHIFT], &range, "遠くまでの範囲")?;
        assert_eq!(
            seen.borrow().last(),
            Some(&vec![2]),
            "先頭の 1 つを通知する"
        );

        press_ctrl_a()?;
        let every = selectable(0, ROWS - 1);
        pump_until(Duration::from_secs(1), || tree.selection() == every);
        assert_eq!(tree.selection(), every, "Ctrl + A の選択");
        assert_eq!(seen.borrow().last(), Some(&vec![0]), "Ctrl + A の通知");

        // Ctrl で 1 行だけ引いても、画面の外の選択は残る。
        let fewer: Vec<usize> = every
            .iter()
            .copied()
            .filter(|&index| index != ROWS - 20)
            .collect();
        click_list_row_expecting(hwnd, tree, ROWS - 20, &[VK_CONTROL], &fewer, "Ctrl で引く")?;
        Some(())
    })
}

/// With many items a `Tree` builds only the rows on screen, in both surfaces: the
/// function passed to `set_row_builder` is not called for the rest, nor for the inside
/// of a collapsed branch, and the content leaves with the row. Items without a row can
/// still be selected, scrolled to and expanded.
fn tree_builds_only_the_rows_on_screen(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem};
    use naui_windows::TreeRow;
    use std::collections::HashSet;

    // 根 100 件、それぞれに子 100 件。
    let items: Vec<TreeItem> = (0..100)
        .map(|_| {
            TreeItem::new("")
                .expanded(true)
                .children((0..100).map(|_| TreeItem::new("")))
        })
        .collect();
    for mode in [SelectionMode::Single, SelectionMode::Multiple] {
        let built = Rc::new(RefCell::new(HashSet::<Vec<usize>>::new()));
        let labels = Rc::new(RefCell::new(Vec::<(Vec<usize>, naui_windows::Label)>::new()));
        let window = ui.window("大きなツリー", 300.0, 320.0)?;
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fill());
        tree.set_selection_mode(mode);
        tree.set_row_builder(&items, {
            let (ui, built, labels) = (ui.clone(), built.clone(), labels.clone());
            move |path| {
                built.borrow_mut().insert(path.to_vec());
                let label = ui.label(&format!("{path:?}"))?;
                labels.borrow_mut().push((path.to_vec(), label.clone()));
                Ok(TreeRow::new(&label))
            }
        });
        window.set_child(&tree);
        let on_screen = |path: &[usize]| {
            labels.borrow().iter().any(|(at, label)| {
                at == path && native::<TextBlock>(label).IsLoaded().unwrap_or(false)
            })
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            assert_eq!(tree.len(), 10_100, "組み立てていない項目も数える");
            assert!(built.borrow().is_empty(), "画面に出るまで組み立てない");
            window.show();
            pump_until(SCROLL_LAYOUT_TIMEOUT, || on_screen(&[0, 0]));
            if !on_screen(&[0, 0]) {
                println!("     (行が画面に載らない環境なので、確かめずに通す)");
                return;
            }
            pump_until(Duration::from_millis(300), || false);
            assert!(
                built.borrow().len() < 200,
                "{mode:?}: 画面の辺りだけを組み立てる ({} 行)",
                built.borrow().len()
            );
            assert!(!built.borrow().contains([90, 50].as_slice()));

            // まだ無い行へ送ると組み立てられ、離れた行の中身は手放す。
            tree.scroll_to_item(&[90, 50]);
            pump_until(SCROLL_LAYOUT_TIMEOUT, || on_screen(&[90, 50]));
            assert!(on_screen(&[90, 50]), "{mode:?}: 送った先の行が出る");
            pump_until(SCROLL_LAYOUT_TIMEOUT, || !on_screen(&[0, 0]));
            assert!(!on_screen(&[0, 0]), "{mode:?}: 離れた行の中身は残さない");

            // 行の中身が無くても選べる。
            tree.set_selected(&[2, 1]);
            assert_eq!(tree.selected(), Some(vec![2, 1]));

            // 閉じた枝の中は組み立てない。
            tree.collapse_all();
            pump_until(Duration::from_millis(500), || false);
            built.borrow_mut().clear();
            tree.refresh();
            pump_until(Duration::from_millis(300), || false);
            assert!(
                built.borrow().iter().all(|path| path.len() == 1),
                "{mode:?}: 閉じた枝の中は組み立てない"
            );
            assert_eq!(tree.selected(), Some(vec![2, 1]), "{mode:?}: 選択は残る");
        }));
        window.close();
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
    }
    Ok(())
}

/// When the user expands a branch for the first time (WinUI expands the node and tells
/// naui), the nodes inside are made then. Until then the node only says it has children.
fn tree_makes_the_inside_of_a_branch_the_user_opens(ui: &Ui) -> Result<()> {
    use naui_core::TreeItem;

    let window = ui.window("枝を開く", 300.0, 240.0)?;
    let tree = ui.tree()?;
    tree.set_sizing(Sizing::fill());
    tree.set_items(&[
        TreeItem::new("src").children(TreeItem::list(["main.rs", "lib.rs"])),
        TreeItem::new("docs"),
    ]);
    let seen = Rc::new(RefCell::new(Vec::<(Vec<usize>, bool)>::new()));
    tree.on_expand({
        let seen = seen.clone();
        move |path, expanded| seen.borrow_mut().push((path.to_vec(), expanded))
    });
    window.set_child(&tree);
    let view = tree.native_tree_view();
    let node = view
        .RootNodes()
        .and_then(|roots| roots.GetAt(0))
        .expect("src の節");
    let inside = || {
        node.Children()
            .and_then(|children| children.Size())
            .expect("子")
    };
    assert!(node.HasUnrealizedChildren().expect("HasUnrealizedChildren"));
    assert_eq!(inside(), 0, "閉じた枝の中の節は作らない");

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let on_screen = || view.ContainerFromNode(&node).is_ok();
        pump_until(SCROLL_LAYOUT_TIMEOUT, on_screen);
        if !on_screen() {
            println!("     (行が画面に載らない環境なので、確かめずに通す)");
            return;
        }
        // naui を通さずに開く。山形を押したときと同じく `Expanding` が届く。
        node.SetIsExpanded(true).expect("SetIsExpanded");
        pump_until(Duration::from_secs(2), || !seen.borrow().is_empty());
        pump_until(Duration::from_millis(300), || false);
        assert_eq!(*seen.borrow(), vec![(vec![0], true)], "1 回だけ通知する");
        assert!(tree.is_expanded(&[0]));
        assert_eq!(inside(), 2, "中の節ができる");
        assert!(!node.HasUnrealizedChildren().expect("HasUnrealizedChildren"));

        // 閉じて開き直しても、作り直さない。
        node.SetIsExpanded(false).expect("SetIsExpanded");
        pump_until(Duration::from_secs(2), || seen.borrow().len() == 2);
        node.SetIsExpanded(true).expect("SetIsExpanded");
        pump_until(Duration::from_secs(2), || seen.borrow().len() == 3);
        assert_eq!(seen.borrow().len(), 3);
        assert_eq!(inside(), 2);
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A selected row under the pointer survives its branch being collapsed and expanded
/// again. Putting the same `ListViewItem` back in the `ListView` while it is selected
/// crashes WinUI as soon as the pointer comes onto it, which ends the whole test run, so
/// this needs a real pointer. Also checks that the keyboard focus goes to the collapsed
/// branch, and that the row keeps its content (text or widget).
///
/// It passes without checking when the window cannot come to the front.
fn tree_selected_row_under_the_pointer_survives_collapsing(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem};
    use naui_windows::TreeRow;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use windows::Foundation::Point as XamlPoint;
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowThreadProcessId, SetCursorPos, WindowFromPoint,
    };

    /// Moves the pointer onto the row with real input. `None`, without moving it, if the
    /// row is not on top there.
    fn point_at(hwnd: HWND, row: &ListViewItem) -> Option<()> {
        let at = row
            .TransformToVisual(None)
            .and_then(|to| {
                to.TransformPoint(XamlPoint {
                    X: 120.0,
                    Y: row.ActualHeight()? as f32 / 2.0,
                })
            })
            .expect("行の位置");
        // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        let mut point = POINT {
            x: (at.X * scale) as i32,
            y: (at.Y * scale) as i32,
        };
        // SAFETY: `point` はこの関数の中で生きている。
        let _ = unsafe { ClientToScreen(hwnd, &mut point) };
        let mut owner = 0;
        // SAFETY: `owner` はこの関数の中で生きている。
        unsafe { GetWindowThreadProcessId(WindowFromPoint(point), Some(&mut owner)) };
        if !foreground_is_ours() || owner != std::process::id() {
            println!("     (行がテストのウィンドウの上に無いので、入力を送らずに通す)");
            return None;
        }
        send_input(mouse_move_to(point));
        pump_until(Duration::from_millis(150), || false);
        Some(())
    }

    let mut pointer = POINT::default();
    // SAFETY: `pointer` はこの関数の中で生きている。
    let _ = unsafe { GetCursorPos(&mut pointer) };
    let mut outcome = Ok(());
    for widgets in [false, true] {
        let window = ui.window("選んだ行を隠して戻す", 320.0, 320.0)?;
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fill());
        tree.set_selection_mode(SelectionMode::Multiple);
        let label = ui.label("lib.rs")?;
        if widgets {
            tree.set_rows(&[
                TreeRow::new(&ui.label("src")?)
                    .expanded(true)
                    .children([TreeRow::new(&ui.label("main.rs")?), TreeRow::new(&label)]),
                TreeRow::new(&ui.label("docs")?),
                TreeRow::new(&ui.label("guide")?),
                TreeRow::new(&ui.label("target")?),
            ]);
        } else {
            tree.set_items(&[
                TreeItem::new("src")
                    .expanded(true)
                    .children(TreeItem::list(["main.rs", "lib.rs"])),
                TreeItem::new("docs"),
                TreeItem::new("guide"),
                TreeItem::new("target"),
            ]);
        }
        window.set_child(&tree);
        let list = tree.native_list_view().expect("複数選択の ListView");
        // 行は 0 src, 1 main.rs, 2 lib.rs, 3 docs, 4 guide, 5 target。閉じても 2 行目の
        // 場所には別の行 (guide) が来る。
        let row = |index: u32| {
            list.Items()
                .and_then(|items| items.GetAt(index))
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行")
        };
        outcome = catch_unwind(AssertUnwindSafe(|| {
            window.show();
            let laid_out = || row(3).ActualHeight().unwrap_or(0.0) > 0.0;
            pump_until(SCROLL_LAYOUT_TIMEOUT, laid_out);
            if !laid_out() {
                println!("     (行が画面に載らない環境なので、確かめずに通す)");
                return;
            }
            let Some(hwnd) = bring_to_front(&window) else {
                return;
            };
            // 前面に出した直後のクリックは落ちることがあるので、届くまで試す。
            for _ in 0..3 {
                if point_at(hwnd, &row(2)).is_none() {
                    return;
                }
                send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
                send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
                pump_until(Duration::from_secs(1), || !tree.selection().is_empty());
                if !tree.selection().is_empty() {
                    break;
                }
            }
            if tree.selection().is_empty() {
                println!("     (クリックが届かない環境なので、確かめずに通す)");
                return;
            }
            assert_eq!(tree.selection(), vec![vec![0, 1]]);
            // 選択の目印が出きるまで待つ。
            pump_until(Duration::from_millis(500), || false);
            let focused = |index| row(index).FocusState() != Ok(FocusState::Unfocused);
            assert!(focused(2), "押した行にフォーカスが移る");

            for round in 0..3 {
                tree.collapse(&[0]);
                pump_until(Duration::from_millis(300), || false);
                assert!(focused(0), "閉じた枝の行にフォーカスが残る ({round} 回目)");
                if point_at(hwnd, &row(1)).is_none() || point_at(hwnd, &row(2)).is_none() {
                    return;
                }
                tree.expand(&[0]);
                pump_until(SCROLL_LAYOUT_TIMEOUT, || {
                    row(2).ActualHeight().unwrap_or(0.0) > 0.0
                });
                assert!(row(2).IsSelected().unwrap_or(false), "選ばれて戻る");
                // 直す前は、ここで戻した行へポインターが乗ると異常終了した。
                if point_at(hwnd, &row(3)).is_none() || point_at(hwnd, &row(2)).is_none() {
                    return;
                }
                assert_eq!(tree.selection(), vec![vec![0, 1]]);
                let name =
                    naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties::GetName(
                        &row(2),
                    );
                assert_eq!(name.expect("名前").to_string(), "lib.rs", "中身も戻る");
                if widgets {
                    let shown = label.native_element().cast::<FrameworkElement>();
                    let shown = shown.expect("FrameworkElement");
                    assert!(shown.IsLoaded().unwrap_or(false), "ウィジェットが行に戻る");
                    assert!(shown.ActualHeight().unwrap_or(0.0) > 0.0);
                }
                // 次の回も、押した行にフォーカスがあるところから始める。
                let _ = row(2).Focus(FocusState::Pointer);
                pump_until(Duration::from_millis(100), || false);
            }
        }));
        window.close();
        if outcome.is_err() {
            break;
        }
    }
    // SAFETY: 引数は値だけ。
    let _ = unsafe { SetCursorPos(pointer.x, pointer.y) };
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The function passed to `Tree::set_row_builder` may operate the tree: replace its
/// items, select and expand. It takes effect once the current event is over.
fn tree_builder_can_touch_the_tree(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem};
    use naui_windows::TreeRow;

    for mode in [SelectionMode::Single, SelectionMode::Multiple] {
        let tree = ui.tree()?;
        tree.set_selection_mode(mode);
        let items = [
            TreeItem::new("").child(TreeItem::new("")),
            TreeItem::new(""),
        ];
        let calls = Rc::new(Cell::new(0));
        tree.set_row_builder(&items, {
            let (ui, tree, calls) = (ui.clone(), tree.clone(), calls.clone());
            move |path| {
                calls.set(calls.get() + 1);
                tree.set_expanded(&[0], true);
                tree.set_selected(&[0, 0]);
                Ok(TreeRow::new(&ui.label(&format!("{path:?}"))?))
            }
        });
        pump_until(Duration::from_millis(300), || false);
        assert!(tree.is_expanded(&[0]), "{mode:?}: 開ける");
        assert_eq!(tree.selected(), Some(vec![0, 0]), "{mode:?}: 選べる");
        // はじめの 2 行 (単一選択では、開いた中の 1 行も) と、出し直した 3 行。
        assert!(
            (5..=6).contains(&calls.get()),
            "{mode:?}: 出し直しは 1 回で済む ({} 回)",
            calls.get()
        );

        // 組み立てる途中で文字の項目に差し替える。残りの行は組み立てない。
        calls.set(0);
        tree.set_row_builder(&items, {
            let (ui, tree, calls) = (ui.clone(), tree.clone(), calls.clone());
            move |_| {
                calls.set(calls.get() + 1);
                tree.set_items(&[TreeItem::new("a"), TreeItem::new("b"), TreeItem::new("c")]);
                Ok(TreeRow::new(&ui.label("古い行")?))
            }
        });
        let rows = || match tree.native_list_view() {
            Some(list) => list.Items().and_then(|items| items.Size()).unwrap_or(0),
            None => tree
                .native_tree_view()
                .RootNodes()
                .and_then(|roots| roots.Size())
                .unwrap_or(0),
        };
        pump_until(Duration::from_secs(2), || rows() == 3);
        assert_eq!(rows(), 3, "{mode:?}: 差し替えた項目が出る");
        assert_eq!(calls.get(), 1, "{mode:?}: 差し替えたあとは呼ばない");
        assert_eq!(tree.len(), 3);
    }
    Ok(())
}

/// A selection set while the list is not on screen yet shows once it is, without
/// notifying. Also after the list leaves the window and comes back.
fn list_shows_the_selection_set_before_it_is_on_screen(ui: &Ui) -> Result<()> {
    use naui_core::ListItem;

    let list = ui.list()?;
    let labels: Vec<String> = (0..20).map(|i| format!("行 {i}")).collect();
    list.set_items(&ListItem::list(labels.iter().map(String::as_str)));
    list.set_sizing(Sizing::fill());
    rows_show_the_selection_set_before_they_are_on_screen(ui, "リストの載る前の選択", &list)
}

/// [`list_shows_the_selection_set_before_it_is_on_screen`] for a table.
fn table_shows_the_selection_set_before_it_is_on_screen(ui: &Ui) -> Result<()> {
    use naui_core::{TableColumn, TableRow};

    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    let labels: Vec<String> = (0..20).map(|i| format!("行 {i}")).collect();
    table.set_rows(&TableRow::list(labels.iter().map(|l| [l.as_str()])));
    table.set_sizing(Sizing::fill());
    rows_show_the_selection_set_before_they_are_on_screen(ui, "表の載る前の選択", &table)
}

fn rows_show_the_selection_set_before_they_are_on_screen<W: RowsForInput + Widget>(
    ui: &Ui,
    title: &str,
    rows: &W,
) -> Result<()> {
    let window = ui.window(title, 240.0, 240.0)?;
    let placeholder = ui.label("外した")?;
    let seen = Rc::new(Cell::new(0));
    rows.on_select({
        let seen = seen.clone();
        move |_| seen.set(seen.get() + 1)
    });
    let is_selected = |index: usize| {
        built_list_row(rows, index)
            .unwrap_or_else(|| panic!("行 {index} が組み立てられていない"))
            .IsSelected()
            .expect("IsSelected")
    };
    // 載った直後に `ListView` が選択を書き換えるなら、それが済むまで待つ。
    let settle = || {
        pump_until(SCROLL_LAYOUT_TIMEOUT, || rows.row_height() > 0.0);
        pump_until(Duration::from_millis(300), || false);
    };

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.set_child(rows);
        rows.set_selection(&[2]);
        window.show();
        settle();
        if rows.scroller().ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        assert_eq!(rows.selection(), vec![2]);
        assert!(is_selected(2), "載る前に選んだ行が画面でも選ばれること");
        assert!(!is_selected(0));

        // 外している間に選び直した行も、戻したときに出る。
        window.set_child(&placeholder);
        pump_until(Duration::from_millis(300), || false);
        rows.set_selection(&[3]);
        window.set_child(rows);
        settle();
        assert_eq!(rows.selection(), vec![3]);
        assert!(is_selected(3), "戻したときに選んだ行が画面でも選ばれること");
        assert!(!is_selected(2));
        assert_eq!(seen.get(), 0, "通知しない経路であること");
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

fn request_focus_needs_the_visual_tree(ui: &Ui) -> Result<()> {
    let input = ui.text_input("")?;
    assert!(!input.request_focus(), "載る前は移せない");
    let label = ui.label("見出し")?;
    assert!(!label.request_focus());
    Ok(())
}

/// There is no public API for triggering keys, so this checks only that they can be
/// attached (actual delivery is checked on real machines).
fn text_widgets_accept_key_handlers(ui: &Ui) -> Result<()> {
    use naui_core::{EventResponse, KeyEvent};
    let handler = |_: &KeyEvent| EventResponse::Continue;
    ui.text_input("")?.on_key_down(handler);
    ui.text_area("")?.on_key_down(handler);
    ui.password_input()?.on_key_down(handler);
    ui.search_input()?.on_key_down(handler);
    ui.number_input(1.0)?.on_key_down(handler);
    ui.editable_combo_box()?.on_key_down(handler);
    Ok(())
}

/// A drag cannot be started from code, so this checks only that the window's root
/// becomes a drop target and that closures can be attached (delivery is checked on
/// real machines).
fn file_drop_makes_the_root_a_drop_target(ui: &Ui) -> Result<()> {
    let window = ui.window("ファイルの受け取り", 320.0, 200.0)?;
    let label = ui.label("ここへ落とす")?;
    label.on_file_drop(|_| {});
    label.on_file_drop(|_| {});
    window.on_file_drop(|_| {});
    window.set_child(&label);
    let root = window.native_window().Content().expect("ウィンドウの中身");
    assert!(root.AllowDrop().expect("AllowDrop"), "根がドロップを受ける");
    // 閉じずに残すと、終わりの `Application::Exit` のあともアプリが終わらない。
    window.close();
    Ok(())
}

/// `on_file_drop` does not require a child: a window without one gets an empty root
/// that takes drops, and a later `set_child` keeps the new root a drop target.
fn file_drop_works_without_a_child(ui: &Ui) -> Result<()> {
    let window = ui.window("子のない窓", 320.0, 200.0)?;
    window.on_file_drop(|_| {});
    let root = window.native_window().Content().expect("受け口の根");
    assert!(
        root.AllowDrop().expect("AllowDrop"),
        "子が無くても根がドロップを受ける"
    );
    window.on_file_drop(|_| {});
    let again = window.native_window().Content().expect("受け口の根");
    assert_eq!(again, root, "付け直しても根は作り直さない");
    window.set_child(&ui.label("あとから置く")?);
    let replaced = window.native_window().Content().expect("ウィンドウの中身");
    assert_ne!(replaced, root, "set_child が根を置き換える");
    assert!(
        replaced.AllowDrop().expect("AllowDrop"),
        "置き換えた根もドロップを受ける"
    );
    window.close();
    Ok(())
}

/// There is no public API for triggering Enter, so this checks only that they can be
/// attached and that attaching them does not change how text and values are handled
/// (actual delivery is checked on real machines).
fn text_widgets_accept_submit_handlers(ui: &Ui) -> Result<()> {
    let input = ui.text_input("ねこ")?;
    input.on_submit(|_: &str| {});
    assert_eq!(input.text(), "ねこ");
    let password = ui.password_input()?;
    password.on_submit(|_: &str| {});
    password.set_text("ひみつ");
    assert_eq!(password.text(), "ひみつ");
    let number = ui.number_input(3.0)?;
    number.on_submit(|_: f64| {});
    assert_eq!(number.value(), 3.0);
    Ok(())
}

/// Focus moves (`GotFocus`) arrive asynchronously, so this checks only that handlers
/// can be attached and reattached (actual delivery is checked on real machines).
fn text_widgets_accept_focus_handlers(ui: &Ui) -> Result<()> {
    let handler = |_: bool| {};
    let input = ui.text_input("")?;
    input.on_focus_change(handler);
    input.on_focus_change(handler);
    ui.text_area("")?.on_focus_change(handler);
    ui.password_input()?.on_focus_change(handler);
    ui.search_input()?.on_focus_change(handler);
    ui.number_input(1.0)?.on_focus_change(handler);
    ui.editable_combo_box()?.on_focus_change(handler);
    Ok(())
}

/// The handler is held by the widget, so dropping it frees the handler (without
/// waiting for the next registration).
fn focus_change_handler_is_freed_with_the_widget(ui: &Ui) -> Result<()> {
    // 通知先が捕まえている状態。解放されれば数が 1 へ戻る。
    let state = Rc::new(());
    let capture = || {
        let state = state.clone();
        move |_: bool| {
            let _ = &state;
        }
    };

    let input = ui.text_input("")?;
    input.on_focus_change(capture());
    // 差し替えても、前の通知先は残らない。
    input.on_focus_change(capture());
    assert_eq!(Rc::strong_count(&state), 2);
    drop(input);
    assert_eq!(Rc::strong_count(&state), 1, "1 行入力の通知先");

    // 表示中の木から外して捨てる。
    let root = ui.stack(Orientation::Vertical)?;
    let area = ui.text_area("")?;
    root.append(&area);
    area.on_focus_change(capture());
    root.remove(0);
    drop(area);
    assert_eq!(
        Rc::strong_count(&state),
        1,
        "外して捨てた複数行入力の通知先"
    );

    ui.password_input()?.on_focus_change(capture());
    ui.search_input()?.on_focus_change(capture());
    ui.number_input(1.0)?.on_focus_change(capture());
    ui.editable_combo_box()?.on_focus_change(capture());
    assert_eq!(Rc::strong_count(&state), 1, "その場で捨てた欄の通知先");
    Ok(())
}

/// The maximum time to wait for a focus move to arrive.
pub(crate) const FOCUS_TIMEOUT: Duration = Duration::from_secs(5);

/// Focus moves (`GotFocus` / `LostFocus`) arrive asynchronously, so messages are
/// pumped while waiting.
fn weak_widget_breaks_the_callback_cycle(ui: &Ui) -> Result<()> {
    let window = ui.window("弱参照", 320.0, 200.0)?;
    let root = ui.stack(Orientation::Vertical)?;
    let mail = ui.text_input(" a@example.com ")?;
    let other = ui.text_input("")?;
    root.append(&mail);
    root.append(&other);
    window.set_child(&root);
    window.show();

    // 通知の中で欄自身を触る。
    let seen = Rc::new(RefCell::new(Vec::new()));
    let weak = mail.downgrade();
    mail.on_focus_change({
        let weak = weak.clone();
        let seen = seen.clone();
        move |focused| {
            seen.borrow_mut().push(focused);
            if let Some(mail) = weak.upgrade() {
                if !focused {
                    mail.set_text(mail.text().trim());
                }
            }
        }
    });
    pump_until(FOCUS_TIMEOUT, || mail.request_focus());
    pump_until(FOCUS_TIMEOUT, || seen.borrow().contains(&true));
    assert!(other.request_focus());
    pump_until(FOCUS_TIMEOUT, || seen.borrow().contains(&false));
    assert_eq!(*seen.borrow(), [true, false]);
    assert_eq!(mail.text(), "a@example.com");

    // 画面から外してハンドルを手放せば、通知が弱参照を持っていても解放される。
    root.remove(0);
    drop(mail);
    assert!(weak.upgrade().is_none(), "外して手放した欄が残っている");

    // 文字入力でないウィジェットにもあり、写しも同じものを指す。
    let label = ui.label("見出し")?;
    label.set_selectable(true);
    let weak_label = label.downgrade();
    assert_eq!(
        weak_label.clone().upgrade().map(|l| l.is_selectable()),
        Some(true)
    );
    drop(label);
    assert!(weak_label.upgrade().is_none());
    window.close();
    Ok(())
}

fn timers_fire_on_the_dispatcher_queue(ui: &Ui) -> Result<()> {
    let tasks = ui.tasks();
    let once = Rc::new(Cell::new(0));
    tasks.after(Duration::from_millis(20), {
        let once = once.clone();
        move || once.set(once.get() + 1)
    });
    let ticks = Rc::new(Cell::new(0));
    let handle: Rc<RefCell<Option<naui_core::Timer>>> = Rc::default();
    let timer = tasks.every(Duration::from_millis(10), {
        let ticks = ticks.clone();
        let handle = handle.clone();
        move || {
            ticks.set(ticks.get() + 1);
            if ticks.get() == 3 {
                if let Some(timer) = handle.borrow().as_ref() {
                    timer.cancel();
                }
            }
        }
    });
    *handle.borrow_mut() = Some(timer.clone());
    assert_eq!(once.get(), 0, "その場では呼ばない");
    pump_until(Duration::from_secs(3), || {
        once.get() == 1 && !timer.is_active()
    });
    assert_eq!(once.get(), 1);
    assert_eq!(ticks.get(), 3, "3 回目で止めた");
    Ok(())
}

fn progress_bar_switches_to_indeterminate(ui: &Ui) -> Result<()> {
    let progress = ui.progress_bar()?;
    progress.set_value(0.4);
    progress.set_indeterminate(true);
    assert!(progress.is_indeterminate());
    progress.set_value(0.7);
    progress.set_indeterminate(false);
    assert!(!progress.is_indeterminate());
    assert_eq!(progress.value(), 0.7);
    Ok(())
}

fn spinner_is_a_progress_ring(ui: &Ui) -> Result<()> {
    let spinner = ui.spinner()?;
    assert!(spinner.is_spinning(), "作った時点で回っている");
    let ring = native::<ProgressRing>(&spinner);
    assert!(ring.IsActive().expect("IsActive"));
    let element: FrameworkElement = ring.cast().expect("FrameworkElement");
    let size = |element: &FrameworkElement| {
        (
            element.Width().expect("Width"),
            element.Height().expect("Height"),
        )
    };
    assert_eq!(size(&element), (32.0, 32.0), "既定スタイルと同じ 32 x 32");

    spinner.set_spinning(false);
    assert!(!spinner.is_spinning());
    assert!(!ring.IsActive().expect("IsActive"));
    spinner.set_spinning(true);
    assert!(ring.IsActive().expect("IsActive"));

    spinner.set_sizing(Sizing::fixed(16.0, 16.0));
    assert_eq!(size(&element), (16.0, 16.0), "固定の大きさに従う");
    spinner.set_sizing(Sizing::new());
    assert_eq!(
        size(&element),
        (32.0, 32.0),
        "指定を外すと既定の大きさに戻る"
    );
    spinner.set_sizing(Sizing::fill_width());
    let (width, height) = size(&element);
    assert!(width.is_nan(), "Fill の軸は親に合わせる: {width}");
    assert_eq!(height, 32.0, "Fill でない軸は既定のまま");
    Ok(())
}

/// An auto-sized spinner starts at the left of a wide cell. A change of sizing
/// after attaching must preserve that placement, and Fill must still stretch.
fn spinner_starts_at_grid_cell(ui: &Ui) -> Result<()> {
    let window = ui.window("Spinner placement", 400.0, 150.0)?;
    let grid = ui.grid()?;
    grid.set_column_track(0, naui_core::Track::FILL);
    grid.set_sizing(Sizing::fill());
    let spinner = ui.spinner()?;
    grid.attach(&spinner, GridCell::new(0, 0));
    let child = native::<FrameworkElement>(&spinner);
    let root = native::<Grid>(&grid);

    // This also catches the regression on machines where windows cannot be laid out.
    assert_eq!(
        child.HorizontalAlignment().expect("横の寄せ方"),
        HorizontalAlignment::Left,
        "既定のスピナーはマスの先頭に置く"
    );
    window.set_child(&grid);
    window.show();
    let width = || child.ActualWidth().unwrap_or(0.0);
    let origin = || {
        child
            .TransformToVisual(&root)
            .and_then(|transform| {
                transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
            })
            .map(|point| f64::from(point.X))
            .unwrap_or(f64::NAN)
    };
    pump_until(SCROLL_LAYOUT_TIMEOUT, || width() > 0.0);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if width() <= 0.0 {
            println!("     (実寸が付かない環境なので、大きさと位置は確かめずに通す)");
            return;
        }
        assert!((width() - 32.0).abs() < 0.5, "既定の幅: {}", width());
        assert!(origin().abs() < 0.5, "既定の位置: {}", origin());

        spinner.set_sizing(Sizing::fixed(16.0, 16.0));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || (width() - 16.0).abs() < 0.5);
        assert!((width() - 16.0).abs() < 0.5, "固定幅: {}", width());
        assert!(origin().abs() < 0.5, "固定幅の位置: {}", origin());

        spinner.set_sizing(Sizing::fill_width());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (width() - root.ActualWidth().unwrap_or(0.0)).abs() < 0.5
        });
        assert!(
            (width() - root.ActualWidth().unwrap_or(0.0)).abs() < 0.5,
            "Fill はマスいっぱい: {}",
            width()
        );
        assert!(origin().abs() < 0.5, "Fill の位置: {}", origin());

        spinner.set_sizing(Sizing::new());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || (width() - 32.0).abs() < 0.5);
        assert!((width() - 32.0).abs() < 0.5, "Auto に戻した幅: {}", width());
        assert!(origin().abs() < 0.5, "Auto に戻した位置: {}", origin());
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// An Auto spinner follows its Stack's cross-axis alignment on both axes.
fn spinner_follows_stack_fill(ui: &Ui) -> Result<()> {
    let window = ui.window("Spinner in a Stack", 400.0, 160.0)?;
    let stack = ui.stack(Orientation::Vertical)?;
    stack.set_sizing(Sizing::fill());
    let spinner = ui.spinner()?;
    stack.append(&spinner);
    let child = native::<FrameworkElement>(&spinner);
    let parent = native::<FrameworkElement>(&stack);
    stack.set_align(Align::Fill);
    assert!(
        child.Width().expect("Width").is_nan(),
        "親の Fill で Auto の固定幅を外す"
    );
    stack.set_align(Align::Center);
    assert_eq!(
        child.Width().expect("Width"),
        32.0,
        "Fill を外すと既定幅に戻る"
    );
    window.set_child(&stack);
    window.show();

    let width = || child.ActualWidth().unwrap_or(0.0);
    let height = || child.ActualHeight().unwrap_or(0.0);
    let parent_width = || parent.ActualWidth().unwrap_or(0.0);
    let parent_height = || parent.ActualHeight().unwrap_or(0.0);
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        width() > 0.0 && parent_width() > 32.0
    });
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if width() <= 0.0 || parent_width() <= 32.0 {
            println!("     (実寸が付かない環境なので、配置は確かめずに通す)");
            return;
        }
        assert!((width() - 32.0).abs() < 0.5, "既定の幅: {}", width());
        assert!((height() - 32.0).abs() < 0.5, "既定の高さ: {}", height());

        stack.set_align(Align::Fill);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (width() - parent_width()).abs() < 0.5
        });
        assert!(
            (width() - parent_width()).abs() < 0.5,
            "縦 Stack の Fill: 子の幅 {}、親の幅 {}",
            width(),
            parent_width()
        );
        assert!((height() - 32.0).abs() < 0.5, "Auto の高さ: {}", height());

        stack.set_align(Align::Start);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || (width() - 32.0).abs() < 0.5);
        assert!(
            (width() - 32.0).abs() < 0.5,
            "Start に戻した幅: {}",
            width()
        );

        spinner.set_sizing(Sizing::fill_width());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (width() - parent_width()).abs() < 0.5
        });
        assert!(
            (width() - parent_width()).abs() < 0.5,
            "子自身の Fill: {}",
            width()
        );
        spinner.set_sizing(Sizing::new());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || (width() - 32.0).abs() < 0.5);
        assert!(
            (width() - 32.0).abs() < 0.5,
            "子を Auto に戻した幅: {}",
            width()
        );

        stack.set_align(Align::Fill);
        spinner.set_spinning(false);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (width() - parent_width()).abs() < 0.5
        });
        assert!(
            (width() - parent_width()).abs() < 0.5,
            "停止中の幅: {}",
            width()
        );
        spinner.set_spinning(true);
        spinner.set_sizing(Sizing::fixed(16.0, 16.0));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || (width() - 16.0).abs() < 0.5);
        assert!((width() - 16.0).abs() < 0.5, "固定幅: {}", width());
        spinner.set_sizing(Sizing::new().max_width(16.0));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || (width() - 16.0).abs() < 0.5);
        assert!((width() - 16.0).abs() < 0.5, "最大幅: {}", width());

        spinner.set_sizing(Sizing::new());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (width() - parent_width()).abs() < 0.5
        });
        assert!(
            (width() - parent_width()).abs() < 0.5,
            "Auto に戻した幅: {}",
            width()
        );

        stack.set_sizing(Sizing::fixed(16.0, 64.0));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (parent_width() - 16.0).abs() < 0.5
        });
        assert!(
            (width() - 16.0).abs() < 0.5,
            "小さい親に合わせた幅: {}",
            width()
        );
        stack.set_sizing(Sizing::fill());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || parent_width() > 32.0);

        stack.set_orientation(Orientation::Horizontal);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            (height() - parent_height()).abs() < 0.5
        });
        assert!((width() - 32.0).abs() < 0.5, "横 Stack の幅: {}", width());
        assert!(
            (height() - parent_height()).abs() < 0.5,
            "横 Stack の Fill: 子の高さ {}、親の高さ {}",
            height(),
            parent_height()
        );

        stack.remove(0);
        assert_eq!(child.Width().expect("Width"), 32.0, "外すと既定幅に戻る");
        assert_eq!(child.Height().expect("Height"), 32.0, "外すと既定高に戻る");

        let filled = ui.stack(Orientation::Vertical).expect("Stack");
        filled.set_align(Align::Fill);
        filled.append(&spinner);
        assert!(
            child.Width().expect("Width").is_nan(),
            "先に親を Fill にして追加しても親の幅に合わせる"
        );
        filled.remove(0);
        assert_eq!(child.Width().expect("Width"), 32.0, "外すと既定幅に戻る");

        let scroll = ui.scroll().expect("Scroll");
        scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
        scroll.set_sizing(Sizing::fill());
        scroll.set_child(&spinner);
        window.set_child(&scroll);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || width() > 32.0);
        assert!(
            width() > 32.0,
            "Scroll の非スクロール軸は広がる: {}",
            width()
        );
        scroll.set_policy(ScrollPolicy::Auto, ScrollPolicy::Auto);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || (width() - 32.0).abs() < 0.5);
        assert!(
            (width() - 32.0).abs() < 0.5,
            "スクロール軸は既定幅: {}",
            width()
        );
        scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || width() > 32.0);
        assert!(width() > 32.0, "非スクロール軸に戻すと広がる: {}", width());
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// An Auto spinner as window content fills the content area, including after a
/// size change or sidebar transition. Fixed and capped sizes remain explicit.
fn spinner_fills_window_content(ui: &Ui) -> Result<()> {
    let window = ui.window("Spinner as window content", 420.0, 200.0)?;
    let spinner = ui.spinner()?;
    let element = native::<FrameworkElement>(&spinner);
    window.set_child(&spinner);

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        assert!(
            element.Width().expect("Width").is_nan(),
            "ウィンドウの幅に合わせる"
        );
        assert!(
            element.Height().expect("Height").is_nan(),
            "ウィンドウの高さに合わせる"
        );
        assert_eq!(
            element.HorizontalAlignment().unwrap(),
            HorizontalAlignment::Stretch
        );
        assert_eq!(
            element.VerticalAlignment().unwrap(),
            VerticalAlignment::Stretch
        );
        window.show();
        let content = window
            .native_window()
            .Content()
            .expect("ウィンドウの中身")
            .cast::<Grid>()
            .expect("根は Grid")
            .Children()
            .expect("根の子")
            .GetAt(2)
            .expect("中身の行")
            .cast::<FrameworkElement>()
            .expect("行は FrameworkElement");
        let size = || {
            (
                element.ActualWidth().unwrap_or(0.0),
                element.ActualHeight().unwrap_or(0.0),
            )
        };
        let content_size = || {
            (
                content.ActualWidth().unwrap_or(0.0),
                content.ActualHeight().unwrap_or(0.0),
            )
        };
        let near =
            |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            content_size().0 > 32.0 && content_size().1 > 32.0
        });
        if content_size().0 <= 32.0 || content_size().1 <= 32.0 {
            println!("     (実寸が付かない環境なので、表示後の配置は確かめずに通す)");
            return;
        }
        pump_until(SCROLL_LAYOUT_TIMEOUT, || near(size(), content_size()));
        assert!(
            near(size(), content_size()),
            "中身の領域 {:?} にスピナー {:?} が収まる",
            content_size(),
            size()
        );

        window.set_size(320.0, 140.0);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            near(size(), content_size()) && (content_size().0 - 320.0).abs() < 1.0
        });
        assert!(
            near(size(), content_size()),
            "窓のサイズ変更に追従: {:?} / {:?}",
            size(),
            content_size()
        );
        assert!(
            (content_size().0 - 320.0).abs() < 1.0,
            "窓の幅も指定どおり変わる: {:?}",
            content_size()
        );

        spinner.set_sizing(Sizing::fixed(16.0, 24.0));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || near(size(), (16.0, 24.0)));
        assert!(
            near(size(), (16.0, 24.0)),
            "明示した固定サイズ: {:?}",
            size()
        );
        spinner.set_sizing(Sizing::new().width(naui_core::Length::Fixed(16.0)));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            near(size(), (16.0, content_size().1))
        });
        assert!(
            near(size(), (16.0, content_size().1)),
            "幅だけ固定: {:?}",
            size()
        );
        spinner.set_sizing(Sizing::new().height(naui_core::Length::Fixed(24.0)));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            near(size(), (content_size().0, 24.0))
        });
        assert!(
            near(size(), (content_size().0, 24.0)),
            "高さだけ固定: {:?}",
            size()
        );
        spinner.set_sizing(Sizing::new().max_width(16.0).max_height(20.0));
        pump_until(SCROLL_LAYOUT_TIMEOUT, || near(size(), (16.0, 20.0)));
        assert!(
            near(size(), (16.0, 20.0)),
            "上限のある Auto サイズ: {:?}",
            size()
        );
        spinner.set_sizing(Sizing::new());
        pump_until(SCROLL_LAYOUT_TIMEOUT, || near(size(), content_size()));
        assert!(
            near(size(), content_size()),
            "Auto を指定し直しても中身いっぱい: {:?}",
            size()
        );

        window.set_child(&spinner);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            element.ActualWidth().unwrap_or(0.0) > 32.0
        });
        assert!(element.Width().unwrap().is_nan(), "同じ子の再設定後も Fill");

        window.set_size(600.0, 200.0);
        let sidebar = ui.sidebar().expect("Sidebar");
        window.set_sidebar(&sidebar);
        window.set_child(&spinner);
        let content = window
            .native_window()
            .Content()
            .unwrap()
            .cast::<Grid>()
            .unwrap()
            .Children()
            .unwrap()
            .GetAt(2)
            .unwrap()
            .cast::<FrameworkElement>()
            .unwrap();
        let left = || {
            element
                .TransformToVisual(&content)
                .and_then(|transform| {
                    transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
                })
                .map(|point| f64::from(point.X))
                .unwrap_or(f64::NAN)
        };
        pump_until(SCROLL_LAYOUT_TIMEOUT, || left() > 32.0 && size().0 > 32.0);
        assert!(left() > 32.0, "サイドバーの右側に置かれる: {}", left());
        assert!(
            (left() + size().0 - content.ActualWidth().unwrap()).abs() < 1.0,
            "サイドバーの右側の幅を埋める: 左 {}、子 {:?}",
            left(),
            size()
        );
        // NavigationView's border can take one logical pixel from the content pane.
        assert!(
            (size().1 - content.ActualHeight().unwrap()).abs() <= 1.0,
            "サイドバーの右側の高さを埋める: {:?}",
            size()
        );
        window.clear_sidebar();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            near(
                size(),
                (
                    content.ActualWidth().unwrap(),
                    content.ActualHeight().unwrap(),
                ),
            )
        });
        assert!(
            near(
                size(),
                (
                    content.ActualWidth().unwrap(),
                    content.ActualHeight().unwrap()
                )
            ),
            "サイドバーを外すと中身いっぱい: {:?}",
            size()
        );

        let replacement = ui.label("Replacement").expect("Label");
        window.set_child(&replacement);
        assert_eq!(element.Width().unwrap(), 32.0, "差し替えると既定幅に戻る");
        assert_eq!(element.Height().unwrap(), 32.0, "差し替えると既定高に戻る");
        assert_eq!(
            element.HorizontalAlignment().unwrap(),
            HorizontalAlignment::Left
        );
        assert_eq!(element.VerticalAlignment().unwrap(), VerticalAlignment::Top);
        let stack = ui.stack(Orientation::Vertical).expect("Stack");
        stack.set_align(Align::Fill);
        stack.append(&spinner);
        assert_eq!(stack.len(), 1, "差し替えたスピナーを別の親へ置ける");
        assert!(element.Width().unwrap().is_nan(), "新しい親の Fill に従う");
        stack.remove(0);
        window.set_child(&spinner);
        assert!(
            element.Width().unwrap().is_nan(),
            "再びウィンドウの幅に合わせる"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    assert_eq!(element.Width().unwrap(), 32.0, "窓を閉じると既定幅に戻る");
    assert_eq!(element.Height().unwrap(), 32.0, "窓を閉じると既定高に戻る");
    Ok(())
}

fn failed_window_attach_keeps_spinner_parent(ui: &Ui) -> Result<()> {
    for with_sidebar in [false, true] {
        let window = ui.window("Failed window attachment", 420.0, 200.0)?;
        let sidebar = ui.sidebar()?;
        if with_sidebar {
            window.set_sidebar(&sidebar);
        }
        let original = ui.spinner()?;
        window.set_child(&original);
        let original_element = native::<FrameworkElement>(&original);

        let stack = ui.stack(Orientation::Vertical)?;
        stack.set_align(Align::End);
        let spinner = ui.spinner()?;
        stack.append(&spinner);
        let child = native::<FrameworkElement>(&spinner);
        window.set_child(&spinner);
        spinner.set_sizing(Sizing::new());
        assert_eq!(child.Width().unwrap(), 32.0, "別の親にいる子の幅を変えない");
        assert_eq!(
            child.HorizontalAlignment().unwrap(),
            HorizontalAlignment::Right,
            "別の親の配置を変えない"
        );
        assert!(
            original_element.Width().unwrap().is_nan(),
            "元のウィンドウの子を維持する"
        );
        let mounted = if with_sidebar {
            sidebar
                .native_navigation_view()
                .Content()
                .unwrap()
                .cast::<UIElement>()
                .unwrap()
        } else {
            window
                .native_window()
                .Content()
                .unwrap()
                .cast::<Grid>()
                .unwrap()
                .Children()
                .unwrap()
                .GetAt(2)
                .unwrap()
                .cast::<Grid>()
                .unwrap()
                .Children()
                .unwrap()
                .GetAt(0)
                .unwrap()
        };
        assert_eq!(
            mounted,
            original.native_element(),
            "元の子はウィンドウ内に残る"
        );
        window.close();
    }
    Ok(())
}

fn window_child_sizing_survives_replacement(ui: &Ui) -> Result<()> {
    let window = ui.window("Window content sizing", 420.0, 200.0)?;
    let label = ui.label("Window content")?;
    label.set_sizing(Sizing::new());
    let element = native::<FrameworkElement>(&label);
    window.set_child(&label);
    assert_eq!(
        element.HorizontalAlignment().unwrap(),
        HorizontalAlignment::Stretch
    );
    assert_eq!(
        element.VerticalAlignment().unwrap(),
        VerticalAlignment::Stretch
    );

    label.set_sizing(Sizing::fixed(50.0, 30.0));
    assert_eq!(
        element.HorizontalAlignment().unwrap(),
        HorizontalAlignment::Left
    );
    assert_eq!(element.VerticalAlignment().unwrap(), VerticalAlignment::Top);
    label.set_sizing(Sizing::new().max_width(100.0));
    assert_eq!(
        element.HorizontalAlignment().unwrap(),
        HorizontalAlignment::Left
    );
    assert_eq!(
        element.VerticalAlignment().unwrap(),
        VerticalAlignment::Stretch
    );
    label.set_sizing(Sizing::new());
    assert_eq!(
        element.HorizontalAlignment().unwrap(),
        HorizontalAlignment::Stretch
    );
    assert_eq!(
        element.VerticalAlignment().unwrap(),
        VerticalAlignment::Stretch
    );

    window.set_child(&ui.label("Replacement")?);
    assert_eq!(
        element.HorizontalAlignment().unwrap(),
        HorizontalAlignment::Left
    );
    assert_eq!(element.VerticalAlignment().unwrap(), VerticalAlignment::Top);
    window.set_child(&label);
    assert_eq!(
        element.HorizontalAlignment().unwrap(),
        HorizontalAlignment::Stretch
    );
    window.close();
    assert_eq!(
        element.HorizontalAlignment().unwrap(),
        HorizontalAlignment::Left
    );
    assert_eq!(element.VerticalAlignment().unwrap(), VerticalAlignment::Top);
    Ok(())
}

fn moved_window_child_keeps_new_parent(ui: &Ui) -> Result<()> {
    let first = ui.window("First window", 300.0, 200.0)?;
    let second = ui.window("Second window", 300.0, 200.0)?;
    let spinner = ui.spinner()?;
    first.set_child(&spinner);
    // The native escape hatch can detach a child without changing naui's old handle.
    let root = first
        .native_window()
        .Content()
        .unwrap()
        .cast::<Grid>()
        .unwrap();
    let content = root
        .Children()
        .unwrap()
        .GetAt(2)
        .unwrap()
        .cast::<Grid>()
        .unwrap();
    content.Children().unwrap().Clear().unwrap();
    second.set_child(&spinner);
    let element = native::<FrameworkElement>(&spinner);
    assert!(element.Width().unwrap().is_nan());
    first.close();
    assert!(
        element.Width().unwrap().is_nan(),
        "古い窓は新しい親の配置を解除しない"
    );
    second.close();
    assert_eq!(
        element.Width().unwrap(),
        32.0,
        "新しい窓を閉じたら既定幅に戻る"
    );
    Ok(())
}

fn sample_rich_text() -> RichText {
    RichText::new()
        .text("a ")
        .bold("b ")
        .colored("c ", TextColor::Danger)
        .link("d", "https://example.com/d")
}

/// The inlines of a label, in order.
fn inlines_of(label: &naui_windows::Label) -> Vec<Inline> {
    let inlines = native::<TextBlock>(label)
        .Inlines()
        .expect("TextBlock の Inlines");
    let count = inlines.Size().expect("Inlines の数");
    (0..count)
        .map(|index| inlines.GetAt(index).expect("Inline"))
        .collect()
}

/// `Run`s are built through `XamlReader`, so this also checks that WinUI accepts the
/// XAML of a bold and colored run (a `{ThemeResource}` that does not resolve fails
/// here).
fn rich_text_builds_inlines(ui: &Ui) -> Result<()> {
    let label = ui.label("")?;
    label.set_rich_text(&sample_rich_text());
    assert_eq!(label.text(), "a b c d");

    let inlines = inlines_of(&label);
    assert_eq!(inlines.len(), 4, "断片ごとに Inline ができること");
    for (index, expected) in ["a ", "b ", "c "].into_iter().enumerate() {
        let run: Run = inlines[index].cast().expect("Run");
        assert_eq!(run.Text().expect("Run の文字列").to_string(), expected);
    }
    let link: Hyperlink = inlines[3].cast().expect("リンクは Hyperlink");
    assert!(
        link.NavigateUri().is_err(),
        "開くかどうかは on_link の答えで決めるので、WinUI に任せない"
    );
    let inside = link.Inlines().expect("Hyperlink の Inlines");
    assert_eq!(inside.Size().expect("数"), 1);
    let run: Run = inside.GetAt(0).expect("Inline").cast().expect("Run");
    assert_eq!(run.Text().expect("Run の文字列").to_string(), "d");

    // 段階と色は `Style` で当たるので、中身に関わらず何度でも変えられる。
    label.set_style(TextStyle::Title);
    label.set_color(TextColor::Secondary);
    assert_eq!(inlines_of(&label).len(), 4, "段階と色で中身は変わらない");
    Ok(())
}

/// `render` sets the same content every time, so the inlines, which hold the selection
/// and the hover state, must stay the same objects.
fn rich_text_same_content_keeps_the_inlines(ui: &Ui) -> Result<()> {
    let label = ui.label("")?;
    label.set_rich_text(&sample_rich_text());
    let before = inlines_of(&label);

    // 作り方が違っても、見せるものが同じなら同じ内容。
    label.set_rich_text(
        &RichText::new()
            .text("a")
            .text(" ")
            .bold("b ")
            .colored("c ", TextColor::Danger)
            .link("d", "https://example.com/d"),
    );
    assert_eq!(
        before,
        inlines_of(&label),
        "同じオブジェクトのままであること"
    );

    label.set_rich_text(&RichText::new().bold("a b c d"));
    assert_ne!(before, inlines_of(&label), "内容が変われば書き換わる");
    assert_eq!(inlines_of(&label).len(), 1);
    Ok(())
}

fn rich_text_goes_back_to_plain_text(ui: &Ui) -> Result<()> {
    let label = ui.label("")?;
    let text_block = native::<TextBlock>(&label);

    // 文字が同じでも、飾りは外れる。
    label.set_rich_text(&RichText::new().bold("abc").link("d", "x:y"));
    label.set_text("abcd");
    assert_eq!(label.text(), "abcd");
    assert_eq!(text_block.Text().expect("文字列").to_string(), "abcd");
    let inlines = inlines_of(&label);
    assert!(
        inlines
            .iter()
            .all(|inline| inline.cast::<Hyperlink>().is_err()),
        "リンクが残らないこと"
    );

    // 飾りの無い RichText は set_text と同じ。
    label.set_rich_text(&RichText::new().bold("abcd"));
    label.set_rich_text(&RichText::new().text("plain"));
    assert_eq!(label.text(), "plain");
    assert_eq!(text_block.Text().expect("文字列").to_string(), "plain");
    Ok(())
}

fn label_can_be_selectable(ui: &Ui) -> Result<()> {
    let label = ui.label("コピーできる文字")?;
    assert!(!label.is_selectable(), "既定は選べない");
    label.set_selectable(true);
    let native = native::<TextBlock>(&label);
    assert!(native
        .IsTextSelectionEnabled()
        .expect("IsTextSelectionEnabled"));
    Ok(())
}

fn open_url_rejects_garbage(ui: &Ui) -> Result<()> {
    assert!(ui.open_url("").is_err());
    Ok(())
}

/// Windows App SDK decides where an unpackaged app's notifications go (their
/// AppUserModelID) the first time `AppNotificationManager` is touched. When naui set
/// the explicit AppUserModelID only after that, `Register` used `Settings::app_id`
/// but the notifications went to a GUID made from the exe, which has no
/// registration, and Windows dropped them while `send` returned `Ok`.
///
/// naui registers the app here, then a notification with its display suppressed (so
/// nothing appears on screen) goes out through the same manager, and must land in the
/// history of `Settings::app_id`.
fn desktop_notifications_go_to_the_app_id(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::Windows::AppNotifications::{
        AppNotification, AppNotificationManager,
    };
    use windows::UI::Notifications::ToastNotificationManager;

    const TAG: &str = "naui-test-app-id";
    const GROUP: &str = "naui-tests";
    // `run_for_test` が渡す Settings と同じ。
    let app_id = HSTRING::from(naui_core::Settings::new("naui tests").app_id);

    // naui に登録させる (`permission` は登録してから設定を読む)。
    let registered = Rc::new(Cell::new(None));
    let slot = registered.clone();
    ui.desktop_notifications()
        .permission(move |result| slot.set(Some(result.is_ok())));
    pump_until(Duration::from_secs(5), || registered.get().is_some());
    if registered.get() != Some(true) {
        println!("     (通知の基盤に登録できない環境なので、確かめずに通す)");
        return Ok(());
    }

    let manager = AppNotificationManager::Default().expect("AppNotificationManager");
    let notification = AppNotification::CreateInstance(&HSTRING::from(
        r#"<toast><visual><binding template="ToastGeneric"><text>naui tests</text></binding></visual></toast>"#,
    ))
    .expect("AppNotification");
    notification.SetTag(&HSTRING::from(TAG)).expect("Tag");
    notification.SetGroup(&HSTRING::from(GROUP)).expect("Group");
    // 画面には出さず、通知センター (履歴) にだけ入れる。
    notification
        .SetSuppressDisplay(true)
        .expect("SuppressDisplay");
    if manager.Show(&notification).is_err() {
        println!("     (通知を出せない環境なので、確かめずに通す)");
        return Ok(());
    }
    let in_history = || {
        ToastNotificationManager::History()
            .and_then(|history| history.GetHistoryWithId(&app_id))
            .map(|shown| {
                shown
                    .into_iter()
                    .any(|toast| toast.Tag().is_ok_and(|tag| tag == TAG))
            })
            .unwrap_or(false)
    };
    let mut found = false;
    pump_until(Duration::from_secs(3), || {
        found = in_history();
        found
    });
    // 管理オブジェクトが出した先 (宛先がずれていれば、その別の AUMID) の一覧。
    // ここにも無いなら、通知を残さない環境 (CI の Windows Server など)。
    let kept_anywhere = found
        || manager
            .GetAllAsync()
            .and_then(|all| all.join())
            .map(|all| {
                all.into_iter()
                    .any(|shown| shown.Tag().is_ok_and(|tag| tag == TAG))
            })
            .unwrap_or(false);
    let _ = manager
        .RemoveByTagAndGroupAsync(&HSTRING::from(TAG), &HSTRING::from(GROUP))
        .and_then(|removal| removal.join());
    if !kept_anywhere {
        println!("     (通知が履歴に残らない環境なので、確かめずに通す)");
        return Ok(());
    }
    assert!(
        found,
        "通知が {app_id} の履歴に入ること (別の AppUserModelID 宛てに出ていない)"
    );
    Ok(())
}

fn accessible_label_and_read_only(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use naui_winui3::Microsoft::UI::Xaml::DependencyObject;
    let button = ui.button("⚙")?;
    button.set_accessible_label(Some("設定"));
    let object = button
        .native_element()
        .cast::<DependencyObject>()
        .expect("DependencyObject");
    assert_eq!(
        AutomationProperties::GetName(&object)
            .expect("Name")
            .to_string(),
        "設定"
    );
    let input = ui.text_input("ログ")?;
    input.set_read_only(true);
    assert!(native::<TextBox>(&input).IsReadOnly().expect("IsReadOnly"));
    Ok(())
}

/// On CI rows get no actual size, so this only checks that scrolling does not break
/// anything and the selection does not change (whether it scrolls to a visible
/// position is checked on real machines).
fn scroll_to_row_keeps_the_selection(ui: &Ui) -> Result<()> {
    use naui_core::{ListItem, TableColumn, TableRow, TreeItem};
    let labels: Vec<String> = (0..50).map(|i| format!("行 {i}")).collect();
    let list = ui.list()?;
    list.set_items(&ListItem::list(labels.iter().map(String::as_str)));
    list.scroll_to_row(40);
    list.scroll_to_row(1000);
    assert!(list.selected().is_none());

    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    table.set_rows(&TableRow::list(labels.iter().map(|l| [l.as_str()])));
    table.scroll_to_row(40);
    assert!(table.selected().is_none());

    let tree = ui.tree()?;
    tree.set_items(&[
        TreeItem::new("上").children(TreeItem::list(labels.iter().map(String::as_str)))
    ]);
    tree.scroll_to_item(&[0, 30]);
    assert!(tree.is_expanded(&[0]), "祖先を開く");
    assert!(tree.selected().is_none());
    Ok(())
}

/// `TextBox` stores newlines as `\r`, but `text()` returns `\n`, the same as the
/// other platforms.
fn text_area_reports_newlines_as_lf(ui: &Ui) -> Result<()> {
    let area = ui.text_area("一\n二")?;
    assert_eq!(area.text(), "一\n二");
    area.set_text("a\r\nb\rc");
    assert_eq!(area.text(), "a\nb\nc");

    // 改行の書き方だけが違う文字列は同じ文字列として扱い、書き直さない。
    // 書き直すとカーソルが先頭へ戻る。
    let text_box = native::<TextBox>(&area);
    text_box.SetSelectionStart(2).expect("カーソルの位置");
    area.set_text("a\r\nb\rc");
    assert_eq!(
        text_box.SelectionStart().expect("カーソルの位置"),
        2,
        "\\r\\n を含む同じ文字列の set_text はカーソルを動かさないこと"
    );
    Ok(())
}

/// Typing a string not among the suggestions and pressing Enter does not erase it,
/// and a string matching a suggestion selects that suggestion. Cancelling with Esc
/// returns to the last confirmed string (including ones written from code).
///
/// Confirming and cancelling with Enter and Esc cannot be triggered through UI
/// Automation, so real keys are sent with `SendInput`. Keys go to the foreground
/// window, so when the foreground is not this test's window (another app is in
/// front, or the template's input field is missing), it passes without sending.
fn editable_combo_box_commits_and_reverts_text(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_RETURN};

    let window = ui.window("編集できるコンボボックス", 240.0, 120.0)?;
    let combo = ui.editable_combo_box()?;
    combo.set_items(&["ab", "z"]);
    let seen = Rc::new(RefCell::new(Vec::<String>::new()));
    combo.on_change({
        let seen = seen.clone();
        move |text: &str| seen.borrow_mut().push(text.to_string())
    });
    window.set_child(&combo);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let native = native::<XamlComboBox>(&combo);
        let part = || {
            native
                .GetTemplateChild(&HSTRING::from("EditableText"))
                .and_then(|part| part.cast::<TextBox>())
        };
        pump_until(KEY_INPUT_TIMEOUT, || part().is_ok());
        let Ok(text_box) = part() else {
            println!("     (テンプレートの入力欄が無い環境なので、確かめずに通す)");
            return;
        };
        // 前のケースのウィンドウが閉じると、前面はほかのアプリへ移っている。
        if bring_to_front(&window).is_none() {
            return;
        }
        if !text_box.Focus(FocusState::Programmatic).unwrap_or(false) {
            println!("     (入力欄へフォーカスを移せない環境なので、確かめずに通す)");
            return;
        }
        // 1 文字目の `TextChanged` は遅れて届くことがあるので、文字列と通知の
        // 両方がそろうまで待つ。
        let settle = |text: &str| {
            pump_until(KEY_INPUT_TIMEOUT, || {
                combo.text() == text && seen.borrow().last().map(String::as_str) == Some(text)
            });
        };
        let key = |c: u8| VIRTUAL_KEY(u16::from(c));

        // 候補に無い文字列。WinUI が `TextSubmitted` を出す。
        if !type_keys(&[key(b'Q')]) {
            return;
        }
        settle("q");
        assert_eq!(combo.text(), "q", "打った文字が入る");
        if !type_keys(&[VK_RETURN]) {
            return;
        }
        assert_eq!(combo.text(), "q", "Enter の後も残る");
        assert_eq!(combo.selected(), None);
        assert_eq!(*seen.borrow(), ["q"], "確定で余計な通知が出ない");

        // プログラムから書いた文字列が、Esc の戻り先になる。
        for written in ["foo", ""] {
            combo.set_text(written);
            let _ = text_box.SelectAll();
            if !type_keys(&[key(b'W')]) {
                return;
            }
            settle("w");
            if !type_keys(&[VK_ESCAPE]) {
                return;
            }
            settle(written);
            assert_eq!(combo.text(), written, "Esc で set_text の値へ戻る");
        }
        assert_eq!(*seen.borrow(), ["q", "w", "foo", "w", ""]);

        // 候補と同じ文字列。打ち直すと、その候補が選ばれる。
        let _ = text_box.SelectAll();
        if !type_keys(&[key(b'Z')]) {
            return;
        }
        settle("z");
        if !type_keys(&[VK_RETURN]) {
            return;
        }
        assert_eq!(combo.text(), "z");
        assert_eq!(combo.selected(), Some(1), "一致する候補が選ばれる");
        assert_eq!(
            native.SelectedIndex().unwrap_or(-1),
            1,
            "ネイティブの選択も候補を指す"
        );
        assert_eq!(*seen.borrow(), ["q", "w", "foo", "w", "", "z"]);
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Keys pressed in a sheet reach the shortcuts of the widgets in it, but not the
/// window's `on_key_down` or shortcuts, so a window's Escape does not keep the sheet
/// from closing.
///
/// The `ContentDialog` is a popup outside the window's content, yet its keys tunnel
/// through the window root's `PreviewKeyDown` too, so this needs real keys
/// (`SendInput`). It passes without checking when the window cannot come to the
/// front.
fn sheet_keys_skip_the_window_shortcuts(ui: &Ui) -> Result<()> {
    use naui_core::{DialogButtons, DialogResponse, EventResponse, Key};
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_F5, VK_F7};

    let window = ui.window("シートの中のキー", 320.0, 200.0)?;
    let outside = ui.text_input("")?;
    window.set_child(&outside);
    let log = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let note = |name: &'static str| {
        let log = log.clone();
        move || log.borrow_mut().push(name)
    };
    window.on_shortcut(Shortcut::from_key(Key::Escape), note("窓の Esc"));
    window.on_shortcut(Shortcut::function(5), note("窓の F5"));
    window.on_key_down({
        let log = log.clone();
        move |_| {
            log.borrow_mut().push("窓の on_key_down");
            EventResponse::Continue
        }
    });
    let sheet = ui.sheet("シート")?;
    let field = ui.text_input("")?;
    field.on_shortcut(Shortcut::function(7), note("欄の F7"));
    sheet.set_child(&field);
    sheet.set_buttons(DialogButtons::new().primary("作成").cancel("やめる"));
    let responses = Rc::new(RefCell::new(Vec::<DialogResponse>::new()));
    sheet.on_response({
        let responses = responses.clone();
        move |response| responses.borrow_mut().push(response)
    });
    // フォーカスを移してから、それが立つまで待つ。
    let focus = |text_box: &TextBox| {
        let focused = || {
            text_box
                .FocusState()
                .is_ok_and(|state| state != FocusState::Unfocused)
        };
        pump_until(KEY_INPUT_TIMEOUT, || {
            let _ = text_box.Focus(FocusState::Programmatic);
            focused()
        });
        focused()
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        if bring_to_front(&window).is_none() {
            return;
        }
        sheet.open();
        if !focus(&native::<TextBox>(&field)) {
            println!("     (シートの欄へフォーカスを移せない環境なので、確かめずに通す)");
            return;
        }
        if !type_keys(&[VK_F7, VK_F5]) {
            return;
        }
        assert_eq!(
            *log.borrow(),
            ["欄の F7"],
            "シートの中の欄のショートカットは届き、窓のものは届かない"
        );
        if !type_keys(&[VK_ESCAPE]) {
            return;
        }
        pump_until(KEY_INPUT_TIMEOUT, || !sheet.is_open());
        assert_eq!(
            *responses.borrow(),
            [DialogResponse::Cancel],
            "Esc はシートが受け取って閉じる"
        );
        assert_eq!(*log.borrow(), ["欄の F7"], "窓の Esc は取らない");

        // 窓の中へ戻れば、窓のショートカットは届く。
        if !focus(&native::<TextBox>(&outside)) {
            println!("     (窓の欄へフォーカスを戻せない環境なので、残りは確かめずに通す)");
            return;
        }
        if !type_keys(&[VK_F5]) {
            return;
        }
        assert_eq!(*log.borrow(), ["欄の F7", "窓の on_key_down", "窓の F5"]);
    }));
    sheet.close();
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The maximum time to wait for key input to take effect.
const KEY_INPUT_TIMEOUT: Duration = Duration::from_secs(3);

/// Presses and releases real keys in order, and pumps messages until they arrive.
///
/// If the foreground window does not belong to this process, it sends nothing and
/// returns `false` (so as not to type into another app). The case then passes without
/// checking.
pub(crate) fn type_keys(keys: &[windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY]) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    let mut owner = 0;
    // SAFETY: `owner` はこの関数の中で生きている。
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner)) };
    if owner != std::process::id() {
        println!("     (テストのウィンドウが前面に無いので、キーを送らずに通す)");
        return false;
    }
    let key = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs: Vec<INPUT> = keys
        .iter()
        .flat_map(|&vk| [key(vk, KEYBD_EVENT_FLAGS(0)), key(vk, KEYEVENTF_KEYUP)])
        .collect();
    // SAFETY: `inputs` は送り終わるまで生きている。
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        println!("     (キーを送れない環境なので、確かめずに通す)");
        return false;
    }
    pump_until(Duration::from_millis(300), || false);
    true
}

/// Whether the foreground window belongs to this process, so real input stays in it.
fn foreground_is_ours() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    let mut owner = 0;
    // SAFETY: `owner` はこの関数の中で生きている。
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner)) };
    owner == std::process::id()
}

/// Brings the window to the front for real input. `None` if it does not get there, and
/// the case then passes without checking.
pub(crate) fn bring_to_front(
    window: &naui_windows::Window,
) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetForegroundWindow, SetWindowPos, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
    };

    let native = window
        .native_window()
        .cast::<naui_winui3::IWindowNative>()
        .expect("IWindowNative");
    // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
    let hwnd = unsafe { native.WindowHandle() }.expect("HWND");
    // SAFETY: 上の HWND を渡すだけ。前面に出せなければ下で分かる。
    let _ = unsafe { SetForegroundWindow(hwnd) };
    // ほかのウィンドウが重なると、押す位置が他へ渡ってしまう。
    // SAFETY: 上の HWND を渡すだけ。ウィンドウごとテストの最後に閉じる。
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE,
        )
    };
    pump_until(Duration::from_millis(300), foreground_is_ours);
    settle(Duration::from_millis(300));
    if !foreground_is_ours() {
        println!("     (テストのウィンドウを前面に出せないので、入力を送らずに通す)");
        return None;
    }
    Some(hwnd)
}

/// Sends one input event and lets it arrive. Sent one at a time with messages pumped in
/// between, like a person's, because `ListView` reads the modifier keys as it handles them.
fn send_input(input: windows::Win32::UI::Input::KeyboardAndMouse::INPUT) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;

    post_input(input);
    // `GetKeyState` はこのスレッドが取り出したところまでの状態なので、変われば届いている。
    // ホイールと移動には見分ける状態が無く、続けて送ると溜まって後からまとめて流れるので、
    // 決まった時間を空ける。
    let sent = pressed_or_released(&input);
    pump_until(Duration::from_millis(60), || {
        // SAFETY: 引数は値だけ。
        sent.is_some_and(|(key, down)| (unsafe { GetKeyState(i32::from(key.0)) } < 0) == down)
    });
}

/// Sends one input event without waiting for it to arrive.
fn post_input(input: windows::Win32::UI::Input::KeyboardAndMouse::INPUT) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT};

    // SAFETY: `input` は送り終わるまで生きている。
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
}

/// The key or mouse button an input presses (`true`) or releases (`false`), if it does.
fn pressed_or_released(
    input: &windows::Win32::UI::Input::KeyboardAndMouse::INPUT,
) -> Option<(
    windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY,
    bool,
)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT_KEYBOARD, INPUT_MOUSE, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        VK_LBUTTON,
    };

    match input.r#type {
        INPUT_KEYBOARD => {
            // SAFETY: 種類がキーボードなので、入っているのは `ki`。
            let key = unsafe { input.Anonymous.ki };
            Some((key.wVk, !key.dwFlags.contains(KEYEVENTF_KEYUP)))
        }
        INPUT_MOUSE => {
            // SAFETY: 種類がマウスなので、入っているのは `mi`。
            let flags = unsafe { input.Anonymous.mi }.dwFlags;
            if flags.contains(MOUSEEVENTF_LEFTDOWN) {
                Some((VK_LBUTTON, true))
            } else if flags.contains(MOUSEEVENTF_LEFTUP) {
                Some((VK_LBUTTON, false))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// A key press or release, for [`send_input`].
fn key_input(
    key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY,
    flags: windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS,
) -> windows::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT};

    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// A mouse event at the pointer, for [`send_input`].
fn mouse_input(
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
    data: u32,
) -> windows::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT};

    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Runs `act` with the modifier keys held.
fn with_modifiers(
    modifiers: &[windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY],
    act: impl FnOnce(),
) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP};

    for &modifier in modifiers {
        send_input(key_input(modifier, KEYBD_EVENT_FLAGS(0)));
    }
    act();
    settle(Duration::from_millis(150));
    if modifiers.is_empty() {
        return;
    }
    for &modifier in modifiers {
        send_input(key_input(modifier, KEYEVENTF_KEYUP));
    }
    settle(Duration::from_millis(100));
}

/// Presses a navigation key with real input. `None`, without sending anything, once the
/// foreground is not this process.
///
/// The key is marked extended, or Windows takes it for the numeric keypad's and lifts
/// Shift around it.
fn press_nav_key(
    modifiers: &[windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY],
    key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY,
) -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP};

    if !foreground_is_ours() {
        println!("     (テストのウィンドウが前面に無いので、キーを送らずに通す)");
        return None;
    }
    with_modifiers(modifiers, || {
        send_input(key_input(key, KEYEVENTF_EXTENDEDKEY));
        send_input(key_input(key, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY));
    });
    Some(())
}

/// Presses Ctrl + A with real input. `None`, without sending anything, once the foreground
/// is not this process.
fn press_ctrl_a() -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL,
    };

    if !foreground_is_ours() {
        println!("     (テストのウィンドウが前面に無いので、キーを送らずに通す)");
        return None;
    }
    let key_a = VIRTUAL_KEY(u16::from(b'A'));
    with_modifiers(&[VK_CONTROL], || {
        send_input(key_input(key_a, KEYBD_EVENT_FLAGS(0)));
        send_input(key_input(key_a, KEYEVENTF_KEYUP));
    });
    Some(())
}

/// What the real-input cases use, which a `List` and a `Table` both have: they are built
/// the same way, so the same scenario has to hold on both.
trait RowsForInput {
    fn list_view(&self) -> ListView;
    fn scroller(&self) -> ScrollViewer;
    fn row_height(&self) -> f64;
    fn selection(&self) -> Vec<usize>;
    fn set_selection(&self, indices: &[usize]);
    fn scroll_to_row(&self, index: usize);
    fn on_select(&self, f: impl FnMut(&[usize]) + 'static);
    fn refresh(&self);
}

macro_rules! rows_for_input {
    ($widget:ty, $scroller:path) => {
        impl RowsForInput for $widget {
            fn list_view(&self) -> ListView {
                self.native_list_view()
            }
            fn scroller(&self) -> ScrollViewer {
                $scroller(self)
            }
            fn row_height(&self) -> f64 {
                self.row_height()
            }
            fn selection(&self) -> Vec<usize> {
                self.selection()
            }
            fn set_selection(&self, indices: &[usize]) {
                self.set_selection(indices)
            }
            fn scroll_to_row(&self, index: usize) {
                self.scroll_to_row(index)
            }
            fn on_select(&self, f: impl FnMut(&[usize]) + 'static) {
                self.on_select(f)
            }
            fn refresh(&self) {
                self.refresh()
            }
        }
    };
}
rows_for_input!(naui_windows::List, list_scroller);
rows_for_input!(naui_windows::Table, table_scroller);

/// The built `ListViewItem` of a row of the whole list.
fn built_list_row(list: &impl RowsForInput, index: usize) -> Option<ListViewItem> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;

    let items = list.list_view().Items().ok()?;
    (0..items.Size().ok()?).find_map(|slot| {
        let row = items.GetAt(slot).ok()?.cast::<ListViewItem>().ok()?;
        (AutomationProperties::GetPositionInSet(&row).ok()? == index as i32 + 1).then_some(row)
    })
}

/// Which row of the whole list has the keyboard focus.
fn focused_list_row(list: &impl RowsForInput) -> Option<usize> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;

    let items = list.list_view().Items().ok()?;
    (0..items.Size().ok()?).find_map(|slot| {
        let row = items.GetAt(slot).ok()?.cast::<ListViewItem>().ok()?;
        let state = row.cast::<Control>().ok()?.FocusState().ok()?;
        let position = AutomationProperties::GetPositionInSet(&row).ok()?;
        (state != FocusState::Unfocused).then_some(position as usize - 1)
    })
}

/// Clicks a row on screen with real input. `None`, without clicking, if the point is not
/// in this process's window. A row out of view fails the case: its point could be anywhere
/// on the screen.
fn click_list_row(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
    index: usize,
    modifiers: &[windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY],
) -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};

    aim_at_list_row(hwnd, list, index)?;
    with_modifiers(modifiers, || {
        send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
        send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
    });
    Some(())
}

/// Puts the pointer over a row on screen. `None`, without moving it, if the point is not in
/// this process's window. A row out of view fails the case: its point could be anywhere on
/// the screen.
fn aim_at_list_row(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
    index: usize,
) -> Option<()> {
    aim_at_row_point(hwnd, list, index, 40.0)
}

/// [`aim_at_list_row`], at a distance from the row's left edge.
fn aim_at_row_point(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
    index: usize,
    x: f32,
) -> Option<()> {
    aim_at_row_spot(hwnd, list, index, x, 0.5)
}

/// [`aim_at_row_point`], at a fraction of the row's height from its top.
fn aim_at_row_spot(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
    index: usize,
    x: f32,
    fraction: f32,
) -> Option<()> {
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

    let mut point = row_screen_point(hwnd, list, index, x, fraction)?;
    for _ in 0..10 {
        // SAFETY: 引数は値だけ。
        let _ = unsafe { SetCursorPos(point.x, point.y) };
        settle(Duration::from_millis(150));
        // 待つ間に行が動いていたら、ほかの行を押してしまうので狙い直す。
        let now = row_screen_point(hwnd, list, index, x, fraction)?;
        if now == point {
            break;
        }
        point = now;
    }
    Some(())
}

/// Where a spot of a row on screen is, in screen pixels. `None` if it is not in this
/// process's window. A row out of view fails the case.
fn row_screen_point(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
    index: usize,
    x: f32,
    fraction: f32,
) -> Option<windows::Win32::Foundation::POINT> {
    use windows::Foundation::Point as XamlPoint;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, WindowFromPoint};

    let row = built_list_row(list, index).unwrap_or_else(|| {
        let first = list.list_view().Items().ok().and_then(|items| items.GetAt(0).ok());
        let first = first.and_then(|item| item.cast::<ListViewItem>().ok()).map(|row| naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties::GetPositionInSet(&row));
        panic!("{index} 行目が組み立てられていない: 先頭 {first:?} 位置 {:?}", list.scroller().VerticalOffset())
    });
    let scroll = list.scroller();
    let middle = row.ActualHeight().expect("行の高さ") as f32 * fraction;
    let row_at = || {
        row.TransformToVisual(None)
            .and_then(|to| to.TransformPoint(XamlPoint { X: x, Y: middle }))
            .expect("行の位置")
    };
    let view = scroll
        .TransformToVisual(None)
        .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
        .expect("表示領域の位置");
    let viewport = scroll.ViewportHeight().expect("表示領域の高さ") as f32;
    // 直前のケースでキーが行を動かしていると、行の位置はスクロールに遅れて付いてくる。
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        let at = row_at();
        at.Y > view.Y && at.Y < view.Y + viewport
    });
    let at = row_at();
    assert!(
        at.Y > view.Y && at.Y < view.Y + viewport,
        "見えている行だけを押す: {index} 行目は {} (表示領域 {}〜{})",
        at.Y,
        view.Y,
        view.Y + viewport
    );
    // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    let mut point = POINT {
        x: (at.X * scale) as i32,
        y: (at.Y * scale) as i32,
    };
    // SAFETY: `point` はこの関数の中で生きている。
    let _ = unsafe { ClientToScreen(hwnd, &mut point) };
    let mut owner = 0;
    // SAFETY: `owner` はこの関数の中で生きている。
    unsafe { GetWindowThreadProcessId(WindowFromPoint(point), Some(&mut owner)) };
    if !foreground_is_ours() || owner != std::process::id() {
        println!("     (押す位置がテストのウィンドウの上に無いので、押さずに通す)");
        return None;
    }
    Some(point)
}

/// A move of the pointer to a point on the primary screen, for [`send_input`].
///
/// Unlike `SetCursorPos`, it arrives as mouse input, which a drag needs to start and
/// follow the pointer.
fn mouse_move_to(
    point: windows::Win32::Foundation::POINT,
) -> windows::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    // SAFETY: 引数は値だけ。
    let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    // 絶対座標は画面を 0〜65535 に引き伸ばした値で渡す。
    let normalize = |at: i32, size: i32| ((at * 65536 + size / 2) / size.max(1)).clamp(0, 65535);
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: normalize(point.x, width),
                dy: normalize(point.y, height),
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Clicks a row to start a case. The first click after coming to the front can be lost, so
/// it is tried again, and if none arrives the case passes without checking.
fn first_click_on_list_row(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
    index: usize,
) -> Option<()> {
    for _ in 0..3 {
        click_list_row(hwnd, list, index, &[])?;
        pump_until(Duration::from_millis(500), || list.selection() == [index]);
        if list.selection() == [index] {
            return Some(());
        }
    }
    println!("     (クリックが届かない環境なので、確かめずに通す)");
    None
}

/// Clicks a row and waits for the selection to become `expected`. A sent click can be slow
/// to arrive or get lost, so it is tried again before the case fails.
fn click_list_row_expecting(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
    index: usize,
    modifiers: &[windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY],
    expected: &[usize],
    what: &str,
) -> Option<()> {
    let scroll = list.scroller();
    let before = scroll.VerticalOffset().expect("位置");
    for attempt in 0..3 {
        if attempt > 0 {
            println!("     ({what}: クリックが反映されないので、もう一度押す)");
        }
        click_list_row(hwnd, list, index, modifiers)?;
        pump_until(Duration::from_secs(1), || list.selection() == expected);
        // フォーカスの自動スクロールで飛ぶと、押下と解放の間ならクリックごと失われる。
        let now = scroll.VerticalOffset().expect("位置");
        assert!(
            (now - before).abs() < 1.0,
            "{what}: クリックで表示が動かないこと: {before} → {now}"
        );
        if list.selection() == expected {
            return Some(());
        }
    }
    assert_eq!(list.selection(), expected, "{what}");
    Some(())
}

/// Shows a list of many rows for real input, runs `scenario`, and puts the pointer back.
fn with_shown_list_for_input(
    ui: &Ui,
    rows: usize,
    scenario: impl FnOnce(windows::Win32::Foundation::HWND, &naui_windows::List) -> Option<()>,
) -> Result<()> {
    let window = ui.window("リストへの実際の入力", 300.0, 240.0)?;
    let list = ui.list()?;
    list.set_selection_mode(naui_core::SelectionMode::Multiple);
    list.set_items(&naui_core::ListItem::list(
        (0..rows).map(|index| format!("行 {index}")),
    ));
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    run_shown_for_input(&window, &list, scenario)
}

/// Shows a table of many rows for real input, runs `scenario`, and puts the pointer back.
fn with_shown_table_for_input(
    ui: &Ui,
    rows: usize,
    scenario: impl FnOnce(windows::Win32::Foundation::HWND, &naui_windows::Table) -> Option<()>,
) -> Result<()> {
    let window = ui.window("表への実際の入力", 300.0, 240.0)?;
    let table = ui.table()?;
    table.set_selection_mode(naui_core::SelectionMode::Multiple);
    table.set_columns(&[
        naui_core::TableColumn::new("名前"),
        naui_core::TableColumn::new("値"),
    ]);
    table.set_row_builder(rows, |index| {
        Ok(naui_windows::TableCells::new()
            .text(format!("行 {index}"))
            .text(format!("{index}")))
    });
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    run_shown_for_input(&window, &table, scenario)
}

/// Shows the window, brings it to the front, runs `scenario`, and puts the pointer back.
fn run_shown_for_input<R: RowsForInput>(
    window: &naui_windows::Window,
    rows: &R,
    scenario: impl FnOnce(windows::Win32::Foundation::HWND, &R) -> Option<()>,
) -> Result<()> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    let mut pointer = POINT::default();
    // SAFETY: `pointer` はこの関数の中で生きている。
    let _ = unsafe { GetCursorPos(&mut pointer) };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = rows.scroller();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && rows.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        if let Some(hwnd) = bring_to_front(window) {
            settle(Duration::from_millis(500));
            let _ = scenario(hwnd, rows);
        }
    }));
    // SAFETY: 引数は値だけ。
    let _ = unsafe { SetCursorPos(pointer.x, pointer.y) };
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Page Up and Page Down move by what is on screen, whether or not every row is built:
/// `ListView` scrolls nothing itself, so it would take all the rows it has as the page.
fn list_page_keys_move_by_a_page(ui: &Ui) -> Result<()> {
    for rows in [1_000, 100] {
        with_shown_list_for_input(ui, rows, |hwnd, list| page_keys_scenario(hwnd, list, rows))?;
    }
    Ok(())
}

/// [`list_page_keys_move_by_a_page`] on a `Table`, built the same way.
fn table_page_keys_move_by_a_page(ui: &Ui) -> Result<()> {
    for rows in [1_000, 100] {
        with_shown_table_for_input(ui, rows, |hwnd, table| {
            page_keys_scenario(hwnd, table, rows)
        })?;
    }
    Ok(())
}

fn page_keys_scenario(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
    rows: usize,
) -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_SHIFT,
    };

    let scroll = list.scroller();
    let seen: Rc<RefCell<Vec<Vec<usize>>>> = Rc::default();
    {
        let seen = seen.clone();
        list.on_select(move |picked: &[usize]| seen.borrow_mut().push(picked.to_vec()));
    }
    let height = list.row_height();
    let page = (scroll.ViewportHeight().expect("高さ") / height).floor() as usize;
    let on_screen = |index: usize| {
        let top = scroll.VerticalOffset().expect("位置");
        let bottom = top + scroll.ViewportHeight().expect("高さ");
        index as f64 * height >= top - 1.0 && (index + 1) as f64 * height <= bottom + 1.0
    };

    first_click_on_list_row(hwnd, list, 1)?;

    // 組み立てた行の端を越えて、1 ページずつ進む。
    let mut at = 1;
    for _ in 0..8 {
        press_nav_key(&[], VK_NEXT)?;
        at += page;
        assert_eq_soon!(list.selection(), [at], "{rows} 行: Page Down の選択");
        assert_eq_soon!(focused_list_row(list), Some(at), "{rows} 行: フォーカス");
        assert_soon!(on_screen(at), "{rows} 行: {at} 行目が見えていること");
        assert_eq_soon!(seen.borrow().last().expect("通知"), &[at], "通知");
    }
    for _ in 0..3 {
        press_nav_key(&[], VK_PRIOR)?;
        at -= page;
        assert_eq_soon!(list.selection(), [at], "{rows} 行: Page Up の選択");
        assert_eq_soon!(focused_list_row(list), Some(at), "{rows} 行: フォーカス");
        assert_soon!(on_screen(at), "{rows} 行: {at} 行目が見えていること");
    }

    // 矢印キーは `ListView` のまま、移った行から続く。
    press_nav_key(&[], VK_DOWN)?;
    at += 1;
    assert_eq_soon!(list.selection(), [at], "{rows} 行: 移った行から続く");

    // Shift は移った行までの範囲、Ctrl はフォーカスだけ。
    press_nav_key(&[VK_SHIFT], VK_NEXT)?;
    let range: Vec<usize> = (at..=at + page).collect();
    assert_eq_soon!(list.selection(), range, "{rows} 行: Shift + Page Down");
    assert_eq_soon!(focused_list_row(list), Some(at + page), "{rows} 行");
    press_nav_key(&[VK_CONTROL], VK_NEXT)?;
    wait_for_late_effects();
    assert_eq!(
        list.selection(),
        range,
        "{rows} 行: Ctrl で選択は変わらない"
    );
    assert_eq_soon!(focused_list_row(list), Some(at + page * 2), "{rows} 行");

    // 端では止まり、同じ選択を通知し直さない。
    scroll_to_row_and_settle(list, rows - 1);
    let what = format!("{rows} 行: 最後の手前の行");
    click_list_row_expecting(hwnd, list, rows - 2, &[], &[rows - 2], &what)?;
    press_nav_key(&[], VK_NEXT)?;
    assert_eq_soon!(list.selection(), [rows - 1], "{rows} 行: 最後の行で止まる");
    let notified = seen.borrow().len();
    press_nav_key(&[], VK_NEXT)?;
    wait_for_late_effects();
    assert_eq!(list.selection(), [rows - 1]);
    assert_eq!(
        seen.borrow().len(),
        notified,
        "{rows} 行: 変わらなければ黙る"
    );

    scroll_to_row_and_settle(list, 0);
    let what = format!("{rows} 行: 先頭の次の行");
    click_list_row_expecting(hwnd, list, 1, &[], &[1], &what)?;
    press_nav_key(&[], VK_PRIOR)?;
    assert_eq_soon!(list.selection(), [0], "{rows} 行: 最初の行で止まる");

    // Home / End は全行の端へ動き、移った行を見せる。
    press_nav_key(&[], VK_END)?;
    assert_eq_soon!(list.selection(), [rows - 1], "{rows} 行: End の選択");
    assert_eq_soon!(focused_list_row(list), Some(rows - 1), "{rows} 行: End");
    assert_soon!(on_screen(rows - 1), "{rows} 行: End の行が見えていること");
    press_nav_key(&[], VK_HOME)?;
    assert_eq_soon!(list.selection(), [0], "{rows} 行: Home の選択");
    assert_eq_soon!(focused_list_row(list), Some(0), "{rows} 行: Home");
    assert_soon!(on_screen(0), "{rows} 行: Home の行が見えていること");

    // Ctrl + A は組み立てていない行も選ぶ。
    press_ctrl_a()?;
    wait_for_late_effects();
    let every: Vec<usize> = (0..rows).collect();
    assert_eq_soon!(list.selection(), every, "{rows} 行: Ctrl + A");
    assert_eq_soon!(seen.borrow().last().expect("通知"), &every, "通知");
    assert_eq!(
        focused_list_row(list),
        Some(0),
        "{rows} 行: フォーカスは動かない"
    );
    assert!(on_screen(0), "{rows} 行: 表示は動かない");
    Some(())
}

/// A Shift range starts from the row the last selection ended on, even after that row has
/// left the range built: `ListView` remembers it only as a place among the rows it has.
fn list_shift_range_keeps_its_anchor_outside_the_window(ui: &Ui) -> Result<()> {
    with_shown_list_for_input(ui, SHIFT_RANGE_ROWS, |hwnd, list| {
        shift_range_scenario(hwnd, list)
    })
}

/// [`list_shift_range_keeps_its_anchor_outside_the_window`] on a `Table`.
fn table_shift_range_keeps_its_anchor_outside_the_window(ui: &Ui) -> Result<()> {
    with_shown_table_for_input(ui, SHIFT_RANGE_ROWS, |hwnd, table| {
        shift_range_scenario(hwnd, table)
    })
}

/// How many rows [`shift_range_scenario`] runs over.
const SHIFT_RANGE_ROWS: usize = 1_000;

fn shift_range_scenario(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
) -> Option<()> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_WHEEL, VK_CONTROL, VK_DOWN, VK_END,
        VK_HOME, VK_NEXT, VK_PRIOR, VK_SHIFT, VK_SPACE, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    const ROWS: usize = SHIFT_RANGE_ROWS;
    let span = |from: usize, to: usize| (from..=to).collect::<Vec<usize>>();
    {
        let scroll = list.scroller();
        let seen: Rc<RefCell<Vec<Vec<usize>>>> = Rc::default();
        {
            let seen = seen.clone();
            list.on_select(move |picked: &[usize]| seen.borrow_mut().push(picked.to_vec()));
        }
        let go_to = |index: usize| {
            scroll_to_row_and_settle(list, index);
        };

        // 起点が窓の中にある間も、同じ結果になる。
        first_click_on_list_row(hwnd, list, 2)?;
        click_list_row_expecting(hwnd, list, 4, &[VK_SHIFT], &span(2, 4), "窓の中の範囲")?;

        // 起点の行が窓から外れたあと。
        go_to(ROWS - 1);
        assert!(built_list_row(list, 2).is_none(), "起点の行が窓の外にある");
        click_list_row_expecting(
            hwnd,
            list,
            ROWS - 2,
            &[VK_SHIFT],
            &span(2, ROWS - 2),
            "窓の外の起点からの範囲",
        )?;
        assert_eq_soon!(
            seen.borrow().last().expect("通知"),
            &span(2, ROWS - 2),
            "利用者へ渡す選択も同じ"
        );
        assert_eq_soon!(focused_list_row(list), Some(ROWS - 2), "押した行へ移る");

        // 起点は動かない。
        click_list_row_expecting(
            hwnd,
            list,
            ROWS - 4,
            &[VK_SHIFT],
            &span(2, ROWS - 4),
            "縮める",
        )?;

        // キーで動かしても同じ起点から伸びる。
        press_nav_key(&[VK_SHIFT], VK_UP)?;
        assert_eq_soon!(list.selection(), span(2, ROWS - 5), "Shift + ↑");
        press_nav_key(&[VK_SHIFT], VK_DOWN)?;
        assert_eq_soon!(list.selection(), span(2, ROWS - 4), "Shift + ↓");
        press_nav_key(&[VK_SHIFT], VK_PRIOR)?;
        let page = (scroll.ViewportHeight().expect("高さ") / list.row_height()).floor() as usize;
        assert_eq_soon!(
            list.selection(),
            span(2, ROWS - 4 - page),
            "Shift + Page Up"
        );

        // Shift + Home / End は、組み立てていない行を越えて全行の端まで。
        press_nav_key(&[VK_SHIFT], VK_END)?;
        assert_eq_soon!(list.selection(), span(2, ROWS - 1), "Shift + End");
        assert_eq_soon!(
            focused_list_row(list),
            Some(ROWS - 1),
            "Shift + End のフォーカス"
        );
        press_nav_key(&[VK_SHIFT], VK_HOME)?;
        assert_eq_soon!(list.selection(), span(0, 2), "Shift + Home");
        assert_eq_soon!(focused_list_row(list), Some(0), "Shift + Home のフォーカス");

        // 手前へ戻って選び直すと、起点が変わる。上へ伸ばしても順序は昇順。
        go_to(ROWS - 1);
        click_list_row_expecting(hwnd, list, ROWS - 3, &[], &[ROWS - 3], "選び直し")?;
        go_to(5);
        click_list_row_expecting(hwnd, list, 5, &[VK_SHIFT], &span(5, ROWS - 3), "上へ伸ばす")?;

        // Ctrl で足し引きした行が次の起点になる。
        let without_seven: Vec<usize> = span(5, ROWS - 3)
            .into_iter()
            .filter(|&row| row != 7)
            .collect();
        click_list_row_expecting(hwnd, list, 7, &[VK_CONTROL], &without_seven, "Ctrl で引く")?;
        click_list_row_expecting(
            hwnd,
            list,
            9,
            &[VK_SHIFT],
            &span(7, 9),
            "Ctrl で触った行が起点",
        )?;

        // コードから選んだ行も起点になる。
        list.set_selection(&[ROWS - 10]);
        click_list_row_expecting(
            hwnd,
            list,
            8,
            &[VK_SHIFT],
            &span(8, ROWS - 10),
            "set_selection の行が起点",
        )?;

        // ホイールのあと、ポインターを動かさずに押した行も分かる。
        click_list_row_expecting(hwnd, list, 7, &[], &[7], "ホイールの前の選択")?;
        let pointer_at = || {
            let mut at = POINT::default();
            // SAFETY: `at` はこの関数の中で生きている。
            let _ = unsafe { GetCursorPos(&mut at) };
            (at.x, at.y)
        };
        let aimed = pointer_at();
        let start = scroll.VerticalOffset().expect("位置");
        // ポインターの下の行と、その行の画面上の位置。
        let under_pointer = || {
            use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
            use windows::Foundation::Point as XamlPoint;
            use windows::Win32::Graphics::Gdi::ClientToScreen;
            use windows::Win32::UI::HiDpi::GetDpiForWindow;
            let mut pointer = POINT::default();
            // SAFETY: `pointer` はこの関数の中で生きている。
            let _ = unsafe { GetCursorPos(&mut pointer) };
            // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
            let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
            let mut origin = POINT::default();
            // SAFETY: `origin` はこの関数の中で生きている。
            let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
            let y = (pointer.y - origin.y) as f32 / scale;
            let items = list.list_view().Items().expect("行");
            (0..items.Size().expect("行の数")).find_map(|slot| {
                let row = items.GetAt(slot).ok()?.cast::<ListViewItem>().ok()?;
                let top = row
                    .TransformToVisual(None)
                    .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
                    .ok()?
                    .Y;
                let bottom = top + row.ActualHeight().ok()? as f32;
                let index = AutomationProperties::GetPositionInSet(&row).ok()? as usize - 1;
                (y >= top && y < bottom).then_some((index, top, y))
            })
        };
        // 続けて送る (人が勢いよく回すのと同じ)。ただし、行が動かないまま何回も積み上げると、
        // 残りが数秒あとにまとめて流れ、押す行を決めたあとで窓が大きく動くことがある。
        // 見た目が動かないうちに送るのは 3 回までにする。
        let mut last_seen = under_pointer();
        let mut unseen = 0;
        for _ in 0..60 {
            if !foreground_is_ours() {
                return None;
            }
            if built_list_row(list, 7).is_none() {
                break;
            }
            if unseen >= 3 {
                pump_until(Duration::from_secs(2), || under_pointer() != last_seen);
            }
            let now = under_pointer();
            if now != last_seen {
                last_seen = now;
                unseen = 0;
            }
            send_input(mouse_input(MOUSEEVENTF_WHEEL, (-480_i32) as u32));
            unseen += 1;
        }
        pump_until(Duration::from_millis(500), || false);
        // ホイールもこの先のクリックも、ポインターの下へ届く。
        if pointer_at() != aimed {
            println!("     (ポインターがほかから動かされたので、確かめずに通す)");
            return None;
        }
        assert!(
            built_list_row(list, 7).is_none(),
            "ホイールで窓が動いている: 位置 {start} → {} ポインター {aimed:?}",
            scroll.VerticalOffset().expect("位置")
        );
        // ホイールのスクロールは少しのあいだ続くので、止まってから押す行を決める。止まったかは
        // 行の位置で見る。`VerticalOffset` はスクロールの途中の値のまま残ることがあり、
        // 行がもう止まっていても、まだ動いていても当てにならない。
        let mut settled = under_pointer();
        pump_until(Duration::from_secs(3), || {
            pump_until(Duration::from_millis(300), || false);
            let now = under_pointer();
            let still = match (now, settled) {
                (Some((now, at, _)), Some((before, was, _))) => {
                    now == before && (at - was).abs() < 0.5
                }
                _ => false,
            };
            settled = now;
            still
        });
        let (pointed, top, y) = under_pointer().expect("ポインターの下の行");
        let height = list.row_height() as f32;
        // ポインターが行の境目 (1 px 以内) にあると、どちらの行に当たるかは XAML の丸め次第。
        // どちらでもよいことにして、押したあとで当たったほうを押した行とする。
        let candidates: Vec<usize> = [
            Some(pointed),
            (y - top < 1.0).then(|| pointed.checked_sub(1)).flatten(),
            (top + height - y <= 1.0).then_some(pointed + 1),
        ]
        .into_iter()
        .flatten()
        .collect();
        // 画面に出ている行が受けたフォーカスは、その行に残る。`VerticalOffset` がスクロールの
        // 途中の値のままでも、行の描かれた位置で見えていると分かる。下の端の行ほど、
        // 古い位置からは画面の外に見える。
        let viewport = scroll.ViewportHeight().expect("高さ");
        let lowest_shown = {
            use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
            use windows::Foundation::Point as XamlPoint;
            let items = list.list_view().Items().expect("行");
            (0..items.Size().expect("行の数"))
                .filter_map(|slot| {
                    let row = items.GetAt(slot).ok()?.cast::<ListViewItem>().ok()?;
                    let top = row
                        .TransformToVisual(&scroll)
                        .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
                        .ok()?
                        .Y as f64;
                    let bottom = top + row.ActualHeight().ok()?;
                    let index = AutomationProperties::GetPositionInSet(&row).ok()? as usize - 1;
                    (top >= 0.0 && bottom <= viewport && !candidates.contains(&index))
                        .then_some((index, row))
                })
                .max_by_key(|(index, _)| *index)
        };
        if let Some((shown, row)) = lowest_shown {
            use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
            use naui_winui3::Microsoft::UI::Xaml::FocusState;
            let focused = row
                .cast::<Control>()
                .and_then(|row| row.Focus(FocusState::Programmatic))
                .unwrap_or(false);
            if !focused || !foreground_is_ours() {
                println!("     (行へフォーカスを渡せない環境なので、確かめずに通す)");
                return None;
            }
            // フォーカスの移り先を直すのは `GotFocus` で、あとから届く。
            pump_until(Duration::from_millis(500), || false);
            assert_eq_soon!(
                focused_list_row(list),
                Some(shown),
                "画面に出ている行のフォーカスは動かない (ホイールのあと、位置 {})",
                scroll.VerticalOffset().expect("位置")
            );
        }
        let hit = || {
            candidates
                .iter()
                .copied()
                .find(|&row| list.selection() == span(7, row))
        };
        for _ in 0..3 {
            with_modifiers(&[VK_SHIFT], || {
                send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
                send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
            });
            pump_until(Duration::from_secs(1), || hit().is_some());
            if hit().is_some() {
                break;
            }
        }
        if pointer_at() != aimed {
            println!("     (ポインターがほかから動かされたので、確かめずに通す)");
            return None;
        }
        let target = hit().unwrap_or(pointed);
        assert_eq_soon!(
            list.selection(),
            span(7, target),
            "ポインターの下の行まで (候補 {candidates:?})"
        );
        // 選択は押した時点で変わる。フォーカスはそのあとで届くことがあるので待つ。
        pump_until(Duration::from_secs(1), || {
            focused_list_row(list) == Some(target)
        });
        assert_eq_soon!(
            focused_list_row(list),
            Some(target),
            "押した行へ移る (ホイールのあと)"
        );

        // 押した行から、キーでも同じ起点のまま伸びる。
        press_nav_key(&[VK_SHIFT], VK_NEXT)?;
        assert_eq_soon!(
            list.selection(),
            span(7, target + page),
            "Shift + Page Down"
        );

        // Space は `ListView` の覚えている位置ではなく、フォーカスの行に効く。
        let cursor = target + page;
        press_nav_key(&[], VK_SPACE)?;
        assert_eq_soon!(list.selection(), [cursor], "Space はその行だけを選ぶ");
        press_nav_key(&[VK_CONTROL], VK_DOWN)?;
        wait_for_late_effects();
        assert_eq!(list.selection(), [cursor], "Ctrl + ↓ はフォーカスだけ");
        press_nav_key(&[VK_CONTROL], VK_SPACE)?;
        assert_eq_soon!(
            list.selection(),
            [cursor, cursor + 1],
            "Ctrl + Space で足す"
        );
        press_nav_key(&[VK_CONTROL], VK_SPACE)?;
        assert_eq_soon!(list.selection(), [cursor], "Ctrl + Space で引く");
        Some(())
    }
}

/// Once scrolling has taken the focused row out of the rows built, XAML puts the focus on a
/// row off screen. That must not move the view, by itself or when a press comes: a press
/// and its release have to land on the same row, or the click is lost.
fn table_view_stays_when_the_focus_is_off_screen(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_WHEEL,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    with_shown_table_for_input(ui, 1_000, |hwnd, table| {
        let scroll = table.scroller();
        let height = table.row_height();
        let position = || scroll.VerticalOffset().expect("位置");
        let first_in_view = || (position() / height).ceil() as usize + 1;
        // 送ったクリックは表示と関係なく失われることがあるので、押し直してよい。押している
        // 間に表示が動くことだけは許さない。解放が別の行へ届いてしまう。
        let hold_and_release = |index: usize, what: &str| -> Option<()> {
            for attempt in 0..3 {
                if attempt > 0 {
                    println!("     ({what}: クリックが反映されないので、もう一度押す)");
                }
                aim_at_list_row(hwnd, table, index)?;
                let before = position();
                send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
                pump_until(Duration::from_millis(400), || false);
                let during = position();
                send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
                assert!(
                    (during - before).abs() < 1.0,
                    "{what}: 押している間に表示が動かないこと: {before} → {during}"
                );
                pump_until(Duration::from_secs(1), || table.selection() == [index]);
                if table.selection() == [index] {
                    break;
                }
            }
            assert_eq_soon!(table.selection(), [index], "{what}: クリックが届くこと");
            assert_eq_soon!(focused_list_row(table), Some(index), "{what}: フォーカス");
            Some(())
        };

        first_click_on_list_row(hwnd, table, 2)?;

        // XAML がするのと同じく、組み立て済みで画面の外にある行へフォーカスを移す。
        scroll_to_row_and_settle(table, 900);
        let off_screen = table
            .list_view()
            .Items()
            .and_then(|items| items.GetAt(0))
            .and_then(|item| item.cast::<ListViewItem>())
            .expect("組み立てた先頭の行");
        let index = AutomationProperties::GetPositionInSet(&off_screen).expect("位置") as usize - 1;
        let before = position();
        assert!(
            ((index + 1) as f64) * height <= before,
            "{index} 行目は表示 {before} より上にあること"
        );
        for state in [
            FocusState::Programmatic,
            FocusState::Keyboard,
            FocusState::Pointer,
        ] {
            // 同じ行のままだと動きが起きないので、いったん見えている行へ移す。
            built_list_row(table, first_in_view())
                .expect("見えている行")
                .cast::<Control>()
                .and_then(|row| row.Focus(FocusState::Programmatic))
                .expect("フォーカス");
            pump_until(Duration::from_millis(200), || false);
            let focused = off_screen
                .cast::<Control>()
                .and_then(|row| row.Focus(state))
                .expect("フォーカス");
            assert!(focused, "画面の外の行がフォーカスを受けること");
            pump_until(Duration::from_secs(1), || false);
            assert!(
                (position() - before).abs() < 1.0,
                "{state:?} のフォーカスで表示が動かないこと: {before} → {}",
                position()
            );
        }
        hold_and_release(first_in_view(), "画面の外にフォーカスがあるとき")?;

        // ホイールでフォーカスの行を窓の外へ出す。端に着かないよう、先の行を残して始める。
        scroll_to_row_and_settle(table, 300);
        hold_and_release(first_in_view(), "ホイールの前")?;
        for round in 0..2 {
            let what = format!("ホイール {round} 回目");
            let left = table.selection()[0];
            // ホイールは表の上にあるポインターにしか効かない。
            aim_at_list_row(hwnd, table, first_in_view())?;
            let start = position();
            let pointer = || {
                let mut at = POINT::default();
                // SAFETY: `at` はこの関数の中で生きている。
                let _ = unsafe { GetCursorPos(&mut at) };
                (at.x, at.y)
            };
            let aimed = pointer();
            for _ in 0..60 {
                if !foreground_is_ours() {
                    println!("     (テストのウィンドウが前面に無いので、ホイールを送らずに通す)");
                    return None;
                }
                if built_list_row(table, left).is_none() {
                    break;
                }
                send_input(mouse_input(MOUSEEVENTF_WHEEL, (-480_i32) as u32));
            }
            if pointer() != aimed {
                println!("     (ポインターがほかから動かされたので、確かめずに通す)");
                return None;
            }
            assert!(
                built_list_row(table, left).is_none(),
                "{what}: フォーカスの行から離れられること: 位置 {start} → {} ポインター {aimed:?}",
                position()
            );
            pump_until(Duration::from_millis(1_500), || false);
            let settled = position();
            pump_until(Duration::from_millis(500), || false);
            assert!(
                (position() - settled).abs() < 1.0,
                "{what}: 遅れて表示が動かないこと: {settled} → {}",
                position()
            );
            hold_and_release(first_in_view(), &what)?;
        }

        // `scroll_to_row` でフォーカスの行を窓の外へ出す。
        for round in 0..4 {
            let what = format!("scroll_to_row {round} 回目");
            scroll_to_row_and_settle(table, if round % 2 == 0 { 300 } else { 900 });
            hold_and_release(first_in_view() + round % 3, &what)?;
        }
        Some(())
    })
}

/// The height of a row of [`list_window_settles_with_rows_of_many_heights`]. Taken from the
/// first row built, a height would put the window where the first row has the other height,
/// over and over.
fn height_that_moves_the_window(index: usize) -> f64 {
    match index % 1_000 >= 900 {
        true => 72.0,
        false => 20.0,
    }
}

/// Rows of many heights do not keep the window moving: the rows' height only settles if it
/// cannot go back and forth with the rows built.
fn list_window_settles_with_rows_of_many_heights(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;

    let window = ui.window("高さの違うリストの行", 300.0, 240.0)?;
    let list = ui.list()?;
    {
        let ui = ui.clone();
        list.set_row_builder(10_000, move |index| {
            let label = ui.label(&format!("行 {index}"))?;
            label.set_sizing(Sizing::fixed(100.0, height_that_moves_the_window(index)));
            Ok(ListRow::new(&label))
        });
    }
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    window_settles_scenario(&window, &list)
}

/// [`list_window_settles_with_rows_of_many_heights`] on a `Table`.
fn table_window_settles_with_rows_of_many_heights(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let window = ui.window("高さの違う表の行", 300.0, 240.0)?;
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    {
        let ui = ui.clone();
        table.set_row_builder(10_000, move |index| {
            let label = ui.label(&format!("行 {index}"))?;
            label.set_sizing(Sizing::fixed(100.0, height_that_moves_the_window(index)));
            Ok(TableCells::new().cell(&label))
        });
    }
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    window_settles_scenario(&window, &table)
}

fn window_settles_scenario(window: &naui_windows::Window, list: &impl RowsForInput) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list.scroller();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && list.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let state = || {
            let items = list.list_view().Items().expect("行");
            let first = items
                .GetAt(0)
                .and_then(|item| item.cast::<ListViewItem>())
                .and_then(|row| AutomationProperties::GetPositionInSet(&row))
                .expect("位置");
            (
                first,
                items.Size().expect("行数"),
                list.row_height().to_bits(),
            )
        };
        // 高さの低い行の位置から、窓の先頭が高い行へ来るところへ送る。
        for target in [1_000, 3_000, 40, 7_000] {
            // 高さが行ごとに違うと、送った行そのものが見えるとは限らない。
            let before = first_row_place(list);
            list.scroll_to_row(target);
            pump_until(Duration::from_secs(2), || first_row_place(list) != before);
            settle_rows(list, Duration::from_secs(2));
            let settled = state();
            pump_until(Duration::from_millis(500), || false);
            assert_eq!(
                state(),
                settled,
                "{target} 行目へ送ったあと、窓が動き続けないこと"
            );
            assert!(
                settled.1 < 200,
                "{target} 行目: 絞られていること: {}",
                settled.1
            );
        }
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// The height of a row of [`list_focus_follows_the_real_place_of_rows`].
fn alternating_row_height(index: usize) -> f64 {
    match index % 2 == 1 {
        true => 100.0,
        false => 20.0,
    }
}

/// Where a row is, when rows differ in height, is known only from the row itself: an
/// estimate from a row height takes rows on screen for rows off it, and the focus is lost.
fn list_focus_follows_the_real_place_of_rows(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;

    let list = ui.list()?;
    {
        let ui = ui.clone();
        list.set_row_builder(100, move |index| {
            let label = ui.label(&format!("行 {index}"))?;
            label.set_sizing(Sizing::fixed(100.0, alternating_row_height(index)));
            Ok(ListRow::new(&label))
        });
    }
    list.set_sizing(Sizing::fill());
    real_place_scenario(ui, &list)
}

/// [`list_focus_follows_the_real_place_of_rows`] on a `Table`.
fn table_focus_follows_the_real_place_of_rows(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    {
        let ui = ui.clone();
        table.set_row_builder(100, move |index| {
            let label = ui.label(&format!("行 {index}"))?;
            label.set_sizing(Sizing::fixed(100.0, alternating_row_height(index)));
            Ok(TableCells::new().cell(&label))
        });
    }
    table.set_sizing(Sizing::fill());
    real_place_scenario(ui, &table)
}

/// Page Up and Page Down move by what is on screen, also when rows differ in height: a page
/// counted in the tallest row's height would be far shorter than the screen.
fn list_page_keys_go_by_the_real_height_of_rows(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;

    let window = ui.window("高さの違うリストの Page", 300.0, 320.0)?;
    let list = ui.list()?;
    {
        let ui = ui.clone();
        list.set_row_builder(100, move |index| {
            let label = ui.label(&format!("行 {index}"))?;
            label.set_sizing(Sizing::fixed(100.0, alternating_row_height(index)));
            Ok(ListRow::new(&label))
        });
    }
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    run_shown_for_input(&window, &list, real_height_pages_scenario)
}

/// [`list_page_keys_go_by_the_real_height_of_rows`] on a `Table`.
fn table_page_keys_go_by_the_real_height_of_rows(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let window = ui.window("高さの違う表の Page", 300.0, 320.0)?;
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    {
        let ui = ui.clone();
        table.set_row_builder(100, move |index| {
            let label = ui.label(&format!("行 {index}"))?;
            label.set_sizing(Sizing::fixed(100.0, alternating_row_height(index)));
            Ok(TableCells::new().cell(&label))
        });
    }
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    run_shown_for_input(&window, &table, real_height_pages_scenario)
}

fn real_height_pages_scenario(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
) -> Option<()> {
    use windows::Foundation::Point as XamlPoint;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_NEXT, VK_PRIOR};

    let scroll = list.scroller();
    let viewport = scroll.ViewportHeight().expect("高さ");
    let position = || scroll.VerticalOffset().expect("位置");
    let top_of = |index: usize| {
        let row = built_list_row(list, index).expect("組み立てた行");
        let at = row
            .TransformToVisual(&scroll)
            .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
            .expect("行の位置");
        f64::from(at.Y) + position()
    };
    let height_of = |index: usize| {
        built_list_row(list, index)
            .expect("組み立てた行")
            .ActualHeight()
            .expect("行の高さ")
    };

    scroll_to_row_and_settle(list, 20);
    click_list_row_expecting(hwnd, list, 20, &[], &[20], "高さの違う行")?;

    // Page Down: 今の行の上端から 1 画面下にある行へ、表示も 1 画面ぶん進む。
    let from = list.selection()[0];
    let below = top_of(from) + viewport;
    let expected = (from..100)
        .find(|&index| top_of(index) + height_of(index) > below)
        .expect("1 画面下の行");
    let before = position();
    press_nav_key(&[], VK_NEXT)?;
    assert_eq_soon!(list.selection(), [expected], "Page Down の行");
    pump_until(Duration::from_secs(1), || {
        (position() - before - viewport).abs() <= 1.0
    });
    let moved = position() - before;
    assert!(
        (moved - viewport).abs() <= 1.0,
        "Page Down で表示が 1 画面ぶん進むこと: {moved} (表示 {viewport})"
    );

    // Page Up: 上端が 1 画面ぶん上か、それより下にある最初の行へ。
    let from = list.selection()[0];
    let above = top_of(from) - viewport;
    let expected = (0..from)
        .find(|&index| top_of(index) >= above)
        .expect("1 画面上の行");
    let before = position();
    press_nav_key(&[], VK_PRIOR)?;
    assert_eq_soon!(list.selection(), [expected], "Page Up の行");
    pump_until(Duration::from_secs(1), || {
        (before - position() - viewport).abs() <= 1.0
    });
    let moved = before - position();
    assert!(
        (moved - viewport).abs() <= 1.0,
        "Page Up で表示が 1 画面ぶん戻ること: {moved} (表示 {viewport})"
    );
    Some(())
}

/// A Shift click reaches the row under the pointer even in the row's margin, which
/// `ListViewItem` keeps to itself, right after a scroll with the pointer left still: no event
/// says which row the pointer is on then.
fn list_shift_click_in_the_margin_after_a_scroll(ui: &Ui) -> Result<()> {
    with_shown_list_for_input(ui, 1_000, shift_click_in_margin_scenario)
}

/// [`list_shift_click_in_the_margin_after_a_scroll`] on a `Table`.
fn table_shift_click_in_the_margin_after_a_scroll(ui: &Ui) -> Result<()> {
    with_shown_table_for_input(ui, 1_000, shift_click_in_margin_scenario)
}

/// Clicks rows after a scroll on a `List` whose rows are custom content (a label placed
/// with `ListRow::new`), in single and in multiple selection. A list of plain text rows
/// is run the same way for comparison.
fn list_custom_rows_click_after_a_scroll(ui: &Ui) -> Result<()> {
    for mode in [
        naui_core::SelectionMode::Single,
        naui_core::SelectionMode::Multiple,
    ] {
        println!("     (自前の内容の行, {mode:?})");
        with_shown_custom_list_for_input(ui, 1_000, mode, custom_rows_click_scenario)?;
    }
    println!("     (文字の行, Single: 比べる)");
    with_shown_list_for_input(ui, 1_000, custom_rows_click_scenario)
}

/// [`list_custom_rows_click_after_a_scroll`] with scrolling back and forth between clicks.
fn list_custom_rows_click_while_scrolling(ui: &Ui) -> Result<()> {
    with_shown_custom_list_for_input(
        ui,
        1_000,
        naui_core::SelectionMode::Single,
        custom_rows_click_while_scrolling,
    )
}

/// Shows a list of `rows` custom-content rows for real input, runs `scenario`, and puts the
/// pointer back.
fn with_shown_custom_list_for_input(
    ui: &Ui,
    rows: usize,
    mode: naui_core::SelectionMode,
    scenario: impl FnOnce(windows::Win32::Foundation::HWND, &naui_windows::List) -> Option<()>,
) -> Result<()> {
    let window = ui.window("自前の内容の行への実際の入力", 300.0, 240.0)?;
    let list = ui.list()?;
    list.set_selection_mode(mode);
    let row_ui = ui.clone();
    // 利用者の行と同じく、Label を横に複数並べた行にする。
    list.set_row_builder(rows, move |index| {
        let row = row_ui.stack(naui_core::Orientation::Horizontal)?;
        row.append(&row_ui.label(&format!("行 {index}"))?);
        row.append(&row_ui.label(&format!("値 {}", index * 37 % 1000))?);
        row.append(&row_ui.label(&format!("補足の文字列 {index} の長さ"))?);
        Ok(naui_windows::ListRow::new(&row))
    });
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    run_shown_for_input(&window, &list, scenario)
}

/// Scrolls with the wheel from row 2, then clicks each row that is on screen and built,
/// and reports the rows whose click did not select them. Each row is clicked once, so a
/// click that is lost shows up as a failure.
fn custom_rows_click_scenario(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
) -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};

    // ポインターを一覧の上に置いてから、同じ場所で回す。
    aim_at_row_point(hwnd, list, 2, 40.0)?;
    for _ in 0..40 {
        if !foreground_is_ours() {
            println!("     (テストのウィンドウが前面に無いので、ホイールを送らずに通す)");
            return None;
        }
        turn_wheel(list, -480);
    }
    settle_rows(list, Duration::from_secs(2));

    let targets = visible_built_rows(list);
    println!(
        "     (位置 {:.0}、表示中の組み立て済みの行 {:?})",
        list.scroller().VerticalOffset().unwrap_or(0.0),
        targets
    );
    assert!(!targets.is_empty(), "表示中の行が組み立てられていない");

    let mut failed = Vec::new();
    for &index in targets.iter().take(8) {
        // 押す位置は行ごとに求め直す。直前のクリックで窓が動くことがあるため。
        if aim_at_row_point(hwnd, list, index, 40.0).is_none() {
            println!("     ({index} 行目の位置へ送れないので、確かめずに通す)");
            return None;
        }
        send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
        send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
        pump_until(Duration::from_secs(1), || list.selection() == [index]);
        let selected = list.selection();
        println!("     ({index} 行目を押した → 選択 {selected:?})");
        if selected != [index] {
            failed.push(index);
        }
    }
    assert!(
        failed.is_empty(),
        "スクロールのあとクリックで選べなかった行: {failed:?}"
    );
    Some(())
}

/// Scrolls down and up in steps with the wheel, and after each step clicks a built row in
/// the middle of the visible ones. Reports the steps whose click did not select that row.
fn custom_rows_click_while_scrolling(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
) -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};

    aim_at_row_point(hwnd, list, 2, 40.0)?;
    let mut failed = Vec::new();
    for step in 0..30 {
        if !foreground_is_ours() {
            println!("     (テストのウィンドウが前面に無いので、ホイールを送らずに通す)");
            return None;
        }
        // 下へ 2 回、上へ 1 回を繰り返す。
        let (notches, delta) = if step % 3 == 2 {
            (3, 480_i32)
        } else {
            (5, -480_i32)
        };
        for _ in 0..notches {
            turn_wheel(list, delta);
        }
        settle_rows(list, Duration::from_secs(2));
        let targets = visible_built_rows(list);
        // 表示中の行が組み立てられていないのは、それ自体が不具合。押さずに進むと、
        // 1 度も押さないまま通ってしまう。
        let Some(&index) = targets.get(targets.len() / 2) else {
            panic!("段 {step}: 表示中の行が組み立てられていない");
        };
        if aim_at_row_point(hwnd, list, index, 40.0).is_none() {
            println!("     (段 {step}: 押す位置へ送れないので、確かめずに通す)");
            return None;
        }
        send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
        send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
        pump_until(Duration::from_secs(1), || list.selection() == [index]);
        let selected = list.selection();
        println!(
            "     (段 {step}: 位置 {:.0}、{index} 行目を押した → 選択 {selected:?})",
            list.scroller().VerticalOffset().unwrap_or(0.0)
        );
        if selected != [index] {
            failed.push((step, index));
        }
    }
    assert!(
        failed.is_empty(),
        "行き来しながらクリックで選べなかった (段, 行): {failed:?}"
    );
    Some(())
}

/// Turns the wheel over the rows and waits for them to move, for at least a frame.
fn turn_wheel(list: &impl RowsForInput, delta: i32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_WHEEL;

    let before = first_row_place(list);
    post_input(mouse_input(MOUSEEVENTF_WHEEL, delta as u32));
    pump_until(Duration::from_millis(16), || false);
    pump_until(Duration::from_millis(160), || {
        first_row_place(list) != before
    });
}

/// How long the rows must stay in place for [`settle_rows`] to take a scroll as over.
const STILL: Duration = Duration::from_millis(150);

/// Waits until the rows have stopped moving, for at most `limit`.
///
/// [`settle`] does not see a scroll: it is animated outside the UI thread, and the
/// messages that report it can be further apart than [`QUIET`].
fn settle_rows(list: &impl RowsForInput, limit: Duration) {
    let place = || (list.scroller().VerticalOffset().ok(), first_row_place(list));
    let mut last = place();
    let mut since = std::time::Instant::now();
    pump_until(limit, || {
        let now = place();
        if now != last {
            last = now;
            since = std::time::Instant::now();
        }
        since.elapsed() >= STILL
    });
}

/// Whether the middle of a row is on screen.
fn row_is_in_view(list: &impl RowsForInput, index: usize) -> bool {
    use windows::Foundation::Point as XamlPoint;

    let scroll = list.scroller();
    let place = || {
        let row = built_list_row(list, index)?;
        let middle = row.ActualHeight().ok()? as f32 / 2.0;
        let at = row
            .TransformToVisual(None)
            .ok()?
            .TransformPoint(XamlPoint { X: 0.0, Y: middle })
            .ok()?;
        let top = scroll
            .TransformToVisual(None)
            .ok()?
            .TransformPoint(XamlPoint { X: 0.0, Y: 0.0 })
            .ok()?;
        Some((at.Y - top.Y, scroll.ViewportHeight().ok()? as f32))
    };
    place().is_some_and(|(at, viewport)| at > 0.0 && at < viewport)
}

/// Scrolls to a row, and waits until it is on screen and has stopped moving.
fn scroll_to_row_and_settle(list: &impl RowsForInput, index: usize) {
    list.scroll_to_row(index);
    pump_until(SCROLL_LAYOUT_TIMEOUT, || row_is_in_view(list, index));
    settle_rows(list, Duration::from_secs(2));
}

/// The first row built and where it is drawn, to see a scroll move the rows.
/// `VerticalOffset` can stay at an old value while they move.
fn first_row_place(list: &impl RowsForInput) -> Option<(i32, f32)> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use windows::Foundation::Point as XamlPoint;

    let row = list.list_view().Items().ok()?.GetAt(0).ok()?;
    let row = row.cast::<ListViewItem>().ok()?;
    let at = row
        .TransformToVisual(None)
        .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
        .ok()?;
    Some((AutomationProperties::GetPositionInSet(&row).ok()?, at.Y))
}

/// The rows of the whole list that are built and lie inside the visible part of the scroll.
fn visible_built_rows(list: &impl RowsForInput) -> Vec<usize> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use windows::Foundation::Point as XamlPoint;

    let scroll = list.scroller();
    let Ok(view) = scroll
        .TransformToVisual(None)
        .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
    else {
        return Vec::new();
    };
    let viewport = scroll.ViewportHeight().unwrap_or(0.0) as f32;
    let Ok(items) = list.list_view().Items() else {
        return Vec::new();
    };
    let count = items.Size().unwrap_or(0);
    let mut out = Vec::new();
    for slot in 0..count {
        let Ok(row) = items
            .GetAt(slot)
            .and_then(|item| item.cast::<ListViewItem>())
        else {
            continue;
        };
        let Ok(at) = row
            .TransformToVisual(None)
            .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
        else {
            continue;
        };
        let height = row.ActualHeight().unwrap_or(0.0) as f32;
        if at.Y > view.Y && at.Y + height < view.Y + viewport {
            if let Ok(position) = AutomationProperties::GetPositionInSet(&row) {
                out.push(position as usize - 1);
            }
        }
    }
    out
}

fn shift_click_in_margin_scenario(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
) -> Option<()> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use windows::Foundation::Point as XamlPoint;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_WHEEL, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    // 行の左端の余白。文字の入れ物より左なので、行の中の `PointerPressed` は来ない。
    const MARGIN: f32 = 4.0;
    let scroll = list.scroller();
    let pointer_at = || {
        let mut at = POINT::default();
        // SAFETY: `at` はこの関数の中で生きている。
        let _ = unsafe { GetCursorPos(&mut at) };
        at
    };
    let click = |what: &str, expected: &dyn Fn() -> bool, modifiers: &[_]| {
        for _ in 0..3 {
            with_modifiers(modifiers, || {
                send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
                send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
            });
            pump_until(Duration::from_secs(1), expected);
            if expected() {
                return;
            }
            println!("     ({what}: クリックが反映されないので、もう一度押す)");
        }
    };

    aim_at_row_point(hwnd, list, 2, MARGIN)?;
    click("余白の行", &|| list.selection() == [2], &[]);
    assert_eq_soon!(list.selection(), [2], "余白を押して選べること");

    // ポインターを動かさずにスクロールする。
    let aimed = pointer_at();
    for _ in 0..60 {
        if !foreground_is_ours() {
            println!("     (テストのウィンドウが前面に無いので、ホイールを送らずに通す)");
            return None;
        }
        if built_list_row(list, 2).is_none() {
            break;
        }
        send_input(mouse_input(MOUSEEVENTF_WHEEL, (-480_i32) as u32));
    }
    // ポインターの下の行を、行そのものの位置で求める。
    // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    let mut origin = POINT::default();
    // SAFETY: `origin` はこの関数の中で生きている。
    let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
    let y = (aimed.y - origin.y) as f32 / scale;
    // ポインターの下の行と、その行の画面上の位置。
    let placed_under_pointer = || {
        let items = list.list_view().Items().ok()?;
        (0..items.Size().ok()?).find_map(|slot| {
            let row = items.GetAt(slot).ok()?.cast::<ListViewItem>().ok()?;
            let top = row
                .TransformToVisual(None)
                .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
                .ok()?;
            let bottom = top.Y + row.ActualHeight().ok()? as f32;
            (y >= top.Y && y < bottom).then(|| {
                let index = AutomationProperties::GetPositionInSet(&row).expect("位置");
                (index as usize - 1, top.Y, bottom)
            })
        })
    };
    let row_under_pointer = || placed_under_pointer().map(|(index, _, _)| index);
    // 止まったかは行の位置で見る。`VerticalOffset` はホイールのスクロールの途中の値のまま
    // 残ることがあり、当てにならない。
    let mut settled = placed_under_pointer();
    pump_until(Duration::from_secs(3), || {
        pump_until(Duration::from_millis(300), || false);
        let now = placed_under_pointer();
        let still = match (now, settled) {
            (Some((now, at, _)), Some((before, was, _))) => now == before && (at - was).abs() < 0.5,
            _ => false,
        };
        settled = now;
        still
    });
    let moved_elsewhere = |at: POINT| at.x != aimed.x || at.y != aimed.y;
    if moved_elsewhere(pointer_at()) {
        println!("     (ポインターがほかから動かされたので、確かめずに通す)");
        return None;
    }
    assert!(built_list_row(list, 2).is_none(), "起点の行が窓の外にある");
    let (pointed, top, bottom) = placed_under_pointer().expect("ポインターの下の行");
    // ポインターが行の境目 (1 px 以内) にあると、どちらの行に当たるかは XAML の丸め次第。
    // どちらでもよいことにして、押したあとで当たったほうを押した行とする。
    let candidates: Vec<usize> = [
        Some(pointed),
        (y - top < 1.0).then(|| pointed.checked_sub(1)).flatten(),
        (bottom - y <= 1.0).then_some(pointed + 1),
    ]
    .into_iter()
    .flatten()
    .collect();
    let hit = || {
        candidates
            .iter()
            .copied()
            .find(|&row| list.selection() == (2..=row).collect::<Vec<usize>>())
    };
    click("余白の Shift クリック", &|| hit().is_some(), &[VK_SHIFT]);
    if moved_elsewhere(pointer_at()) {
        println!("     (ポインターがほかから動かされたので、確かめずに通す)");
        return None;
    }
    let target = hit().unwrap_or(pointed);
    let range: Vec<usize> = (2..=target).collect();
    let picked = list.selection();
    assert_eq!(
        (
            picked.first().copied(),
            picked.last().copied(),
            picked.len()
        ),
        (Some(2), Some(target), range.len()),
        "余白の Shift クリックの範囲"
    );
    assert_eq_soon!(focused_list_row(list), Some(target), "押した行へ移る");

    // ポインターのイベントが何も起きないスクロールのあとでも、同じ。
    click("選び直し", &|| list.selection() == [target], &[]);
    assert_eq_soon!(list.selection(), [target], "選び直せること");
    for (round, to) in [400, 800, 200, 600].into_iter().enumerate() {
        let anchor = list.selection()[0];
        list.scroll_to_row(to);
        // 行の位置はスクロールに遅れて付いてくる。特に GPU の無い環境で遅い。
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            row_under_pointer().is_some_and(|row| row.abs_diff(to) <= 10)
        });
        let under = row_under_pointer().expect("ポインターの下の行");
        assert!(
            under.abs_diff(to) <= 10,
            "{round} 回目: {to} 行目の近くへ送られること: {under} 行目 位置 {:?}",
            scroll.VerticalOffset()
        );
        let range: Vec<usize> = (anchor.min(under)..=anchor.max(under)).collect();
        click(
            "スクロールのあとの Shift クリック",
            &|| list.selection() == range,
            &[VK_SHIFT],
        );
        if moved_elsewhere(pointer_at()) {
            println!("     (ポインターがほかから動かされたので、確かめずに通す)");
            return None;
        }
        let picked = list.selection();
        assert_eq!(
            (
                picked.first().copied(),
                picked.last().copied(),
                picked.len()
            ),
            (range.first().copied(), range.last().copied(), range.len()),
            "{round} 回目: {anchor} 行目から {under} 行目までの範囲"
        );
        assert_eq_soon!(
            focused_list_row(list),
            Some(under),
            "{round} 回目: 押した行へ移る"
        );
        click("次の起点", &|| list.selection() == [under], &[]);
    }

    // 窓が動かないところだと、`ListView` の範囲は押した行より後ろまで続く。押した行が範囲の
    // どちらの端かは、ポインターの乗っている行でしか分からない。
    let anchor = list.selection()[0];
    let height = list.row_height();
    let view = scroll.VerticalOffset().expect("位置");
    let offset = PropertyValue::CreateDouble(view - height * 2.0)
        .and_then(|value| value.cast::<windows::Foundation::IReference<f64>>())
        .expect("送り先");
    scroll
        .ChangeViewWithOptionalAnimation(None, &offset, None, true)
        .expect("スクロール");
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        row_under_pointer().is_some_and(|row| row < anchor)
    });
    let under = row_under_pointer().expect("ポインターの下の行");
    assert!(
        under < anchor,
        "起点より上の行を押すこと: {under} / {anchor} 位置 {view} → {:?}",
        scroll.VerticalOffset()
    );
    let range: Vec<usize> = (under..=anchor).collect();
    click(
        "上へ戻った Shift クリック",
        &|| list.selection() == range,
        &[VK_SHIFT],
    );
    if moved_elsewhere(pointer_at()) {
        println!("     (ポインターがほかから動かされたので、確かめずに通す)");
        return None;
    }
    assert_eq_soon!(list.selection(), range, "上へ戻った Shift クリックの範囲");
    assert_eq_soon!(focused_list_row(list), Some(under), "上へ戻った行へ移る");
    Some(())
}

fn real_place_scenario(ui: &Ui, list: &(impl RowsForInput + Widget)) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use windows::Foundation::Point as XamlPoint;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_TAB};

    let window = ui.window("高さの違う行のフォーカス", 300.0, 320.0)?;
    let stack = ui.stack(Orientation::Vertical)?;
    let button = ui.button("手前")?;
    stack.set_sizing(Sizing::fill());
    stack.append(&button);
    stack.append(list);
    window.set_child(&stack);
    run_shown_for_input(&window, list, |hwnd, list| {
        let scroll = list.scroller();
        // 行そのものの位置で、見えているかを確かめる。
        let visible = |index: usize| {
            let Some(row) = built_list_row(list, index) else {
                return false;
            };
            let top = row
                .TransformToVisual(&scroll)
                .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
                .expect("行の位置");
            let bottom = f64::from(top.Y) + row.ActualHeight().expect("行の高さ");
            bottom > 0.0 && f64::from(top.Y) < scroll.ViewportHeight().expect("高さ")
        };
        let target = 50;
        scroll_to_row_and_settle(list, target);
        assert_soon!(visible(target), "{target} 行目が見えていること");
        click_list_row_expecting(hwnd, list, target, &[], &[target], "高さの違う行")?;
        assert_eq_soon!(focused_list_row(list), Some(target), "押した行へ移る");

        // 組み立て直しても、見えている行のフォーカスは戻る。
        list.refresh();
        pump_until(Duration::from_millis(500), || false);
        assert_eq_soon!(
            focused_list_row(list),
            Some(target),
            "組み立て直したあともフォーカスが残ること"
        );
        press_nav_key(&[], VK_DOWN)?;
        assert_eq_soon!(list.selection(), [target + 1], "次のキーが効くこと");
        assert_soon!(visible(target + 1), "移った行が見えていること");

        // 手前のボタンから Tab で入っても、見えている行へ付く。
        scroll_to_row_and_settle(list, 20);
        let _ = native::<XamlButton>(&button).Focus(FocusState::Keyboard);
        pump_until(FOCUS_TIMEOUT, || {
            native::<Control>(&button).FocusState() != Ok(FocusState::Unfocused)
        });
        press_nav_key(&[], VK_TAB)?;
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            focused_list_row(list).is_some_and(visible)
        });
        let Some(focused) = focused_list_row(list) else {
            println!("     (Tab で行へ入らない環境なので、確かめずに通す)");
            return None;
        };
        assert!(
            visible(focused),
            "Tab で見えている行へ入ること: {focused} 行目"
        );
        Some(())
    })
}

/// The arrow keys carry on past the rows built, as the rows follow.
fn table_arrow_keys_go_past_the_rows_built(ui: &Ui) -> Result<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_UP};

    with_shown_table_for_input(ui, 1_000, |hwnd, table| {
        let scroll = table.scroller();
        let height = table.row_height();
        let on_screen = |index: usize| {
            let top = scroll.VerticalOffset().expect("位置");
            let bottom = top + scroll.ViewportHeight().expect("高さ");
            index as f64 * height >= top - 1.0 && (index + 1) as f64 * height <= bottom + 1.0
        };
        first_click_on_list_row(hwnd, table, 0)?;
        let built = table.list_view().Items().expect("行").Size().expect("行数") as usize;
        for at in 1..=built + 6 {
            press_nav_key(&[], VK_DOWN)?;
            assert_eq_soon!(table.selection(), [at], "↓");
            assert_eq_soon!(focused_list_row(table), Some(at), "↓ のフォーカス");
            assert_soon!(on_screen(at), "{at} 行目が見えていること");
        }
        press_nav_key(&[], VK_UP)?;
        assert_eq_soon!(table.selection(), [built + 5], "↑");
        Some(())
    })
}

/// A table with an `Auto` height whose parent gives it no more room than that scrolls
/// itself, so the keys are the same as with a height set. One with nowhere to scroll leaves
/// them to `ListView`.
fn table_keys_depend_on_whether_it_scrolls(ui: &Ui) -> Result<()> {
    use naui_core::{TableColumn, TableRow};
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_NEXT};

    let window = ui.window("Auto の高さの表", 300.0, 240.0)?;
    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    let labels: Vec<String> = (0..1_000).map(|index| format!("行 {index}")).collect();
    table.set_rows(&TableRow::list(labels.iter().map(|l| [l.as_str()])));
    window.set_child(&table);
    run_shown_for_input(&window, &table, |hwnd, table| {
        let scroll = table.scroller();
        assert!(scroll.ScrollableHeight().expect("高さ") > 0.0, "自分で動く");
        let page = (scroll.ViewportHeight().expect("高さ") / table.row_height()).floor() as usize;
        first_click_on_list_row(hwnd, table, 1)?;
        press_nav_key(&[], VK_NEXT)?;
        assert_eq_soon!(table.selection(), [1 + page], "Auto の高さの Page Down");
        Some(())
    })?;

    let window = ui.window("スクロールしない表", 300.0, 400.0)?;
    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    table.set_rows(&TableRow::list(labels[..4].iter().map(|l| [l.as_str()])));
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    run_shown_for_input(&window, &table, |hwnd, table| {
        let scroll = table.scroller();
        assert_eq!(scroll.ScrollableHeight().expect("高さ"), 0.0, "動かない");
        first_click_on_list_row(hwnd, table, 0)?;
        press_nav_key(&[], VK_DOWN)?;
        assert_eq_soon!(table.selection(), [1], "↓");
        press_nav_key(&[], VK_NEXT)?;
        assert_eq_soon!(table.selection(), [3], "Page Down は最後の行まで");
        Some(())
    })
}

/// A disabled row is passed over, and a single selection stays one row whatever the
/// modifier keys, even with the row selected before out of the rows built.
fn table_single_selection_stays_one_row(ui: &Ui) -> Result<()> {
    use naui_core::{TableColumn, TableRow};
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_DOWN, VK_SHIFT, VK_UP};

    let window = ui.window("単一選択の表", 300.0, 240.0)?;
    let table = ui.table()?;
    table.set_columns(&[TableColumn::new("名前")]);
    let rows: Vec<TableRow> = (0..1_000)
        .map(|index| TableRow::new([format!("行 {index}")]).enabled(index != 3))
        .collect();
    table.set_rows(&rows);
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    run_shown_for_input(&window, &table, |hwnd, table| {
        first_click_on_list_row(hwnd, table, 1)?;
        press_nav_key(&[], VK_DOWN)?;
        assert_eq_soon!(table.selection(), [2], "↓");
        press_nav_key(&[], VK_DOWN)?;
        assert_eq_soon!(table.selection(), [4], "無効の行を飛ばす");
        press_nav_key(&[], VK_UP)?;
        assert_eq_soon!(table.selection(), [2], "手前へも飛ばす");
        press_nav_key(&[VK_SHIFT], VK_DOWN)?;
        assert_eq_soon!(table.selection(), [4], "単一選択では Shift でも 1 行");

        scroll_to_row_and_settle(table, 800);
        assert!(built_list_row(table, 4).is_none(), "選んだ行が窓の外にある");
        click_list_row_expecting(hwnd, table, 799, &[VK_CONTROL], &[799], "Ctrl クリック")
    })
}

/// [`list_keeps_rows_that_stay_in_the_window`] on a `Table`.
fn table_keeps_rows_that_stay_in_the_window(ui: &Ui) -> Result<()> {
    use naui_core::ROW_WINDOW_OVERSCAN;
    use naui_windows::TableCells;
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use std::collections::HashMap;

    const ROWS: usize = 1_000;
    const TARGET: usize = 100;
    let window = ui.window("表の窓に残る行", 240.0, 160.0)?;
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    let inputs: Rc<RefCell<HashMap<usize, naui_windows::TextInput>>> = Rc::default();
    let builds: Rc<RefCell<HashMap<usize, usize>>> = Rc::default();
    {
        let ui = ui.clone();
        let inputs = inputs.clone();
        let builds = builds.clone();
        table.set_row_builder(ROWS, move |index| {
            *builds.borrow_mut().entry(index).or_default() += 1;
            let input = ui.text_input(&format!("行 {index}"))?;
            inputs.borrow_mut().insert(index, input.clone());
            Ok(TableCells::new().cell(&input))
        });
    }
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = table_scroller(&table);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && table.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        table.scroll_to_row(TARGET);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            inputs.borrow().contains_key(&TARGET)
        });
        let input = inputs.borrow().get(&TARGET).cloned().expect("送った先の行");
        pump_until(FOCUS_TIMEOUT, || input.request_focus());
        let focused = || {
            input
                .native_element()
                .cast::<Control>()
                .and_then(|control| control.FocusState())
                .is_ok_and(|state| state != FocusState::Unfocused)
        };
        if !focused() {
            println!("     (フォーカスを受けられない環境なので、確かめずに通す)");
            return;
        }
        let built = builds.borrow()[&TARGET];

        // 窓が先へ動いても、入力欄の行は窓の中に残っている。
        let next = TARGET + ROW_WINDOW_OVERSCAN;
        table.scroll_to_row(next);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            builds.borrow().contains_key(&next)
        });
        assert!(builds.borrow().contains_key(&next), "窓が動いていること");
        assert!(focused(), "窓が動いても入力欄にフォーカスが残ること");
        assert_eq!(
            builds.borrow()[&TARGET],
            built,
            "残る行は組み立て直さないこと"
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Replacing the rows from inside the function that builds a row leaves only the new rows,
/// however far the build had got. The rows kept from before must not stay behind.
fn table_builder_can_replace_the_rows(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;

    /// What the old builder does when it reaches a row, once.
    type Replace = Box<dyn FnOnce()>;

    let window = ui.window("表の行の差し替え", 240.0, 160.0)?;
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    let replace: Rc<RefCell<Option<Replace>>> = Rc::default();
    {
        let replace = replace.clone();
        table.set_row_builder(1_000, move |index| {
            let pending = replace.borrow_mut().take();
            if let Some(pending) = pending {
                pending();
            }
            Ok(TableCells::new().text(format!("古い {index}")))
        });
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = table_scroller(&table);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && table.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        pump_until(Duration::from_millis(300), || false);
        *replace.borrow_mut() = Some(Box::new({
            let table = table.clone();
            move || {
                table.set_row_builder(2_000, |index| {
                    Ok(TableCells::new().text(format!("新しい {index}")))
                });
            }
        }));
        // 窓が動いて増える行の組み立ての中で、差し替わる。
        let built = table.list_view().Items().expect("行").Size().expect("行数") as usize;
        table.scroll_to_row(built + 2);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || table.len() == 2_000);
        assert_eq!(table.len(), 2_000, "差し替わること");
        pump_until(Duration::from_millis(300), || false);

        let items = table.list_view().Items().expect("行");
        let count = items.Size().expect("行数");
        assert!(count > 0, "行があること");
        for slot in 0..count {
            let row = items
                .GetAt(slot)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行");
            assert_eq!(
                AutomationProperties::GetSizeOfSet(&row).expect("全行数"),
                2_000,
                "古い行が残らないこと"
            );
            let index = AutomationProperties::GetPositionInSet(&row).expect("位置") - 1;
            let text = row
                .Content()
                .and_then(|content| content.cast::<Grid>())
                .and_then(|grid| grid.Children())
                .and_then(|children| children.GetAt(0))
                .and_then(|cell| cell.cast::<TextBlock>())
                .and_then(|cell| cell.Text())
                .unwrap_or_default()
                .to_string();
            assert_eq!(text, format!("新しい {index}"), "新しい行の中身");
        }
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// What `ListView` did along the arrows is kept where naui moves the cursor: a disabled row
/// is passed over, and a single selection follows the cursor even with Shift.
fn list_arrow_keys_pass_over_disabled_rows(ui: &Ui) -> Result<()> {
    use naui_core::ListItem;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_SHIFT, VK_UP};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    let window = ui.window("矢印キーと無効の行", 300.0, 240.0)?;
    let list = ui.list()?;
    let items: Vec<ListItem> = (0..60)
        .map(|index| ListItem::new(format!("行 {index}")).enabled(index != 3))
        .collect();
    list.set_items(&items);
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    let mut pointer = POINT::default();
    // SAFETY: `pointer` はこの関数の中で生きている。
    let _ = unsafe { GetCursorPos(&mut pointer) };
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Option<()> {
        window.show();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || list.row_height() > 0.0);
        let hwnd = bring_to_front(&window)?;
        settle(Duration::from_millis(500));

        first_click_on_list_row(hwnd, &list, 1)?;
        press_nav_key(&[], VK_DOWN)?;
        assert_eq_soon!(list.selection(), [2], "↓");
        press_nav_key(&[], VK_DOWN)?;
        assert_eq_soon!(list.selection(), [4], "無効の行を飛ばす");
        press_nav_key(&[], VK_UP)?;
        assert_eq_soon!(list.selection(), [2], "手前へも飛ばす");
        press_nav_key(&[VK_SHIFT], VK_DOWN)?;
        assert_eq_soon!(list.selection(), [4], "単一選択では Shift でも 1 行");
        Some(())
    }));
    // SAFETY: 引数は値だけ。
    let _ = unsafe { SetCursorPos(pointer.x, pointer.y) };
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// How many rows [`keys_over_unselectable_rows_scenario`] runs over.
const UNSELECTABLE_ROWS: usize = 1_000;

/// Whether a row of [`keys_over_unselectable_rows_scenario`] can be selected.
fn is_selectable_in_scenario(index: usize) -> bool {
    index != 0 && index != 3 && !(20..=80).contains(&index) && index != UNSELECTABLE_ROWS - 1
}

/// Moving the selection passes over rows that cannot be selected, such as headings, so it
/// never ends up empty. Ctrl moves only the focus, so it can still stop on them.
fn list_keys_pass_over_rows_that_cannot_be_selected(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;

    let window = ui.window("選べない行とキー", 300.0, 240.0)?;
    let list = ui.list()?;
    list.set_selection_mode(naui_core::SelectionMode::Multiple);
    {
        let ui = ui.clone();
        list.set_row_builder(UNSELECTABLE_ROWS, move |index| {
            Ok(ListRow::new(&ui.label(&format!("行 {index}"))?)
                .selectable(is_selectable_in_scenario(index)))
        });
    }
    list.set_row_selectable(is_selectable_in_scenario);
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    run_shown_for_input(&window, &list, keys_over_unselectable_rows_scenario)
}

/// [`list_keys_pass_over_rows_that_cannot_be_selected`] on a `Table`.
fn table_keys_pass_over_rows_that_cannot_be_selected(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let window = ui.window("表の選べない行とキー", 300.0, 240.0)?;
    let table = ui.table()?;
    table.set_selection_mode(naui_core::SelectionMode::Multiple);
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    table.set_row_builder(UNSELECTABLE_ROWS, |index| {
        Ok(TableCells::new()
            .text(format!("行 {index}"))
            .selectable(is_selectable_in_scenario(index)))
    });
    table.set_row_selectable(is_selectable_in_scenario);
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    run_shown_for_input(&window, &table, keys_over_unselectable_rows_scenario)
}

/// Whether a row of [`keys_over_long_unknown_runs_scenario`] can be selected. The runs are
/// longer than the rows built, and nothing says so before they are built.
fn is_selectable_in_long_runs(index: usize) -> bool {
    !(20..=300).contains(&index) && !(350..=480).contains(&index) && index < 900
}

/// Without `set_row_selectable`, a row is known not to be selectable only once built. A run
/// of those longer than the rows built is still passed over, in one key press.
fn list_keys_pass_over_long_runs_only_the_builder_knows(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;

    let window = ui.window("長く続く選べない行", 300.0, 240.0)?;
    let list = ui.list()?;
    {
        let ui = ui.clone();
        list.set_row_builder(1_000, move |index| {
            Ok(ListRow::new(&ui.label(&format!("行 {index}"))?)
                .selectable(is_selectable_in_long_runs(index)))
        });
    }
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    run_shown_for_input(&window, &list, keys_over_long_unknown_runs_scenario)
}

/// [`list_keys_pass_over_long_runs_only_the_builder_knows`] on a `Table`.
fn table_keys_pass_over_long_runs_only_the_builder_knows(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let window = ui.window("表の長く続く選べない行", 300.0, 240.0)?;
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    table.set_row_builder(1_000, |index| {
        Ok(TableCells::new()
            .text(format!("行 {index}"))
            .selectable(is_selectable_in_long_runs(index)))
    });
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    run_shown_for_input(&window, &table, keys_over_long_unknown_runs_scenario)
}

/// When no row ahead can be selected, a key moving the selection leaves the view and the rows
/// built where they were. Looking for one builds rows far away, and they must not stay built
/// in place of the rows on screen.
fn list_keeps_its_rows_when_no_row_ahead_can_be_selected(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;

    let window = ui.window("先に選べる行が無いリスト", 300.0, 240.0)?;
    let list = ui.list()?;
    {
        let ui = ui.clone();
        list.set_row_builder(1_000, move |index| {
            Ok(ListRow::new(&ui.label(&format!("行 {index}"))?).selectable(index < 300))
        });
    }
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    run_shown_for_input(&window, &list, no_row_ahead_scenario)
}

/// [`list_keeps_its_rows_when_no_row_ahead_can_be_selected`] on a `Table`.
fn table_keeps_its_rows_when_no_row_ahead_can_be_selected(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let window = ui.window("先に選べる行が無い表", 300.0, 240.0)?;
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    table.set_row_builder(1_000, |index| {
        Ok(TableCells::new()
            .text(format!("行 {index}"))
            .selectable(index < 300))
    });
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    run_shown_for_input(&window, &table, no_row_ahead_scenario)
}

fn no_row_ahead_scenario(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
) -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_DOWN, VK_UP};

    let scroll = list.scroller();
    let height = list.row_height();
    // 画面に見えている行が、どれも組み立ててあること。
    let missing_on_screen = || {
        let top = scroll.VerticalOffset().expect("位置");
        let bottom = top + scroll.ViewportHeight().expect("高さ");
        let first = (top / height).floor() as usize;
        let last = ((bottom / height).ceil() as usize).min(999);
        (first..=last)
            .filter(|&index| built_list_row(list, index).is_none())
            .collect::<Vec<usize>>()
    };

    scroll_to_row_and_settle(list, 299);
    click_list_row_expecting(hwnd, list, 299, &[], &[299], "最後の選べる行")?;
    // Ctrl はフォーカスだけなので、選べない行へ移れる。
    press_nav_key(&[VK_CONTROL], VK_DOWN)?;
    assert_eq_soon!(focused_list_row(list), Some(300), "Ctrl + ↓ で選べない行へ");
    let before = scroll.VerticalOffset().expect("位置");

    // その先は最後まで選べない。探しても見つからない。
    press_nav_key(&[], VK_DOWN)?;
    wait_for_late_effects();
    assert_eq!(list.selection(), [299], "選択は変わらない");
    assert_eq!(focused_list_row(list), Some(300), "フォーカスも動かない");
    assert_eq!(
        scroll.VerticalOffset().expect("位置"),
        before,
        "表示は動かない"
    );
    assert_eq!(
        missing_on_screen(),
        Vec::<usize>::new(),
        "キーのすぐあとも、見えている行が組み立ててあること"
    );
    pump_until(Duration::from_millis(500), || false);
    assert_eq!(
        missing_on_screen(),
        Vec::<usize>::new(),
        "見えている行が組み立ててあること"
    );

    // 次のキーもその行から続く。
    press_nav_key(&[], VK_UP)?;
    assert_eq_soon!(list.selection(), [299], "↑ で手前の選べる行へ");
    assert_eq_soon!(focused_list_row(list), Some(299), "↑ のフォーカス");
    Some(())
}

fn keys_over_long_unknown_runs_scenario(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
) -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_END, VK_UP};

    let scroll = list.scroller();
    let height = list.row_height();
    let on_screen = |index: usize| {
        let top = scroll.VerticalOffset().expect("位置");
        let bottom = top + scroll.ViewportHeight().expect("高さ");
        index as f64 * height >= top - 1.0 && (index + 1) as f64 * height <= bottom + 1.0
    };
    let check = |expected: usize, what: &str| {
        assert_eq_soon!(list.selection(), [expected], "{what}: 選択");
        assert_eq_soon!(focused_list_row(list), Some(expected), "{what}: フォーカス");
        assert_soon!(
            on_screen(expected),
            "{what}: {expected} 行目が見えていること"
        );
    };

    // 先へ: 組み立てた行の端を越えて続く。
    scroll_to_row_and_settle(list, 19);
    click_list_row_expecting(hwnd, list, 19, &[], &[19], "長い行の手前")?;
    press_nav_key(&[], VK_DOWN)?;
    check(301, "↓ で先の選べる行へ");
    press_nav_key(&[], VK_UP)?;
    check(19, "↑ で手前の選べる行へ");

    // 手前へ: まだ組み立てていない行を越える。
    scroll_to_row_and_settle(list, 481);
    click_list_row_expecting(hwnd, list, 481, &[], &[481], "手前へ越える行")?;
    press_nav_key(&[], VK_UP)?;
    check(349, "↑ で手前の選べる行へ (未構築)");

    // 最後まで選べない行が続くときは、その手前で止まる。
    press_nav_key(&[], VK_END)?;
    check(899, "End は選べる最後の行へ");
    press_nav_key(&[], VK_DOWN)?;
    wait_for_late_effects();
    check(899, "その先に選べる行が無ければ動かない");
    Some(())
}

fn keys_over_unselectable_rows_scenario(
    hwnd: windows::Win32::Foundation::HWND,
    list: &impl RowsForInput,
) -> Option<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_SHIFT, VK_SPACE, VK_UP,
    };

    const ROWS: usize = UNSELECTABLE_ROWS;
    first_click_on_list_row(hwnd, list, 2)?;
    press_nav_key(&[], VK_DOWN)?;
    assert_eq_soon!(list.selection(), [4], "↓ は選べない行を飛ばす");
    assert_eq_soon!(focused_list_row(list), Some(4), "フォーカスも飛ばす");
    press_nav_key(&[], VK_UP)?;
    assert_eq_soon!(list.selection(), [2], "↑ も選べない行を飛ばす");
    press_nav_key(&[], VK_HOME)?;
    assert_eq_soon!(list.selection(), [1], "Home は選べる最初の行へ");

    // Ctrl はフォーカスだけなので止まれる。その上の Space は選択を変えない。
    press_nav_key(&[VK_CONTROL], VK_DOWN)?;
    press_nav_key(&[VK_CONTROL], VK_DOWN)?;
    assert_eq_soon!(
        focused_list_row(list),
        Some(3),
        "Ctrl は選べない行にも止まる"
    );
    assert_eq!(list.selection(), [1], "選択は変わらない");
    press_nav_key(&[], VK_SPACE)?;
    wait_for_late_effects();
    assert_eq!(list.selection(), [1], "選べない行の上の Space は何もしない");
    press_nav_key(&[], VK_DOWN)?;
    assert_eq_soon!(list.selection(), [4], "そこから次の選べる行へ");

    // Shift も止まらない。範囲に選べない行は入らない。
    click_list_row_expecting(hwnd, list, 2, &[], &[2], "Shift の前の選択")?;
    press_nav_key(&[VK_SHIFT], VK_DOWN)?;
    assert_eq_soon!(list.selection(), [2, 4], "Shift + ↓");
    assert_eq_soon!(focused_list_row(list), Some(4), "Shift + ↓ のフォーカス");

    // 窓より長く続く選べない行も越える。
    scroll_to_row_and_settle(list, 19);
    click_list_row_expecting(hwnd, list, 19, &[], &[19], "長い選べない行の手前")?;
    press_nav_key(&[], VK_DOWN)?;
    assert_eq_soon!(list.selection(), [81], "窓より先の選べる行へ");
    assert_eq_soon!(focused_list_row(list), Some(81), "移った行にフォーカス");
    press_nav_key(&[], VK_UP)?;
    assert_eq_soon!(list.selection(), [19], "手前へも越える");
    press_nav_key(&[], VK_NEXT)?;
    assert!(
        is_selectable_in_scenario(list.selection()[0]),
        "Page Down も選べる行で止まる"
    );

    // 端の行が選べないときは、その手前で止まる。
    press_nav_key(&[], VK_END)?;
    assert_eq_soon!(list.selection(), [ROWS - 2], "End は選べる最後の行へ");
    press_nav_key(&[], VK_DOWN)?;
    wait_for_late_effects();
    assert_eq!(
        list.selection(),
        [ROWS - 2],
        "その先に選べる行が無ければ動かない"
    );
    assert_eq!(
        focused_list_row(list),
        Some(ROWS - 2),
        "フォーカスも動かない"
    );
    Some(())
}

/// Tab lands on a row on screen, so the next key does not pull the view elsewhere: focus
/// changes do not scroll a list that scrolls itself.
fn list_tab_focuses_a_row_on_screen(ui: &Ui) -> Result<()> {
    let list = ui.list()?;
    list.set_items(&naui_core::ListItem::list(
        (0..1_000).map(|index| format!("行 {index}")),
    ));
    list.set_sizing(Sizing::fill());
    tab_focus_scenario(ui, &list)
}

/// [`list_tab_focuses_a_row_on_screen`] on a `Table`.
fn table_tab_focuses_a_row_on_screen(ui: &Ui) -> Result<()> {
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    table.set_row_builder(1_000, |index| {
        Ok(naui_windows::TableCells::new().text(format!("行 {index}")))
    });
    table.set_sizing(Sizing::fill());
    tab_focus_scenario(ui, &table)
}

fn tab_focus_scenario(ui: &Ui, list: &(impl RowsForInput + Widget)) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_TAB};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    let window = ui.window("Tab で行へ", 300.0, 280.0)?;
    let stack = ui.stack(Orientation::Vertical)?;
    let button = ui.button("手前")?;
    stack.set_sizing(Sizing::fill());
    stack.append(&button);
    stack.append(list);
    window.set_child(&stack);
    let mut pointer = POINT::default();
    // SAFETY: `pointer` はこの関数の中で生きている。
    let _ = unsafe { GetCursorPos(&mut pointer) };
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Option<()> {
        window.show();
        let scroll = list.scroller();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && list.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return None;
        }
        bring_to_front(&window)?;
        settle(Duration::from_millis(500));
        scroll_to_row_and_settle(list, 500);
        let before = scroll.VerticalOffset().expect("位置");
        let height = list.row_height();
        let on_screen = |index: usize| {
            let top = scroll.VerticalOffset().expect("位置");
            let bottom = top + scroll.ViewportHeight().expect("高さ");
            (index + 1) as f64 * height > top && (index as f64) * height < bottom
        };

        let _ = native::<XamlButton>(&button).Focus(FocusState::Keyboard);
        pump_until(FOCUS_TIMEOUT, || {
            native::<Control>(&button).FocusState() != Ok(FocusState::Unfocused)
        });
        press_nav_key(&[], VK_TAB)?;
        // 直前のケースでキーが行を動かしていると、`GotFocus` も遅れて届く。
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            focused_list_row(list).is_some_and(on_screen)
        });
        let Some(focused) = focused_list_row(list) else {
            println!("     (Tab で行へ入らない環境なので、確かめずに通す)");
            return None;
        };
        assert!(
            on_screen(focused),
            "Tab で画面の中の行へ入ること: {focused} 行目"
        );
        let after_tab = scroll.VerticalOffset().expect("位置");
        assert!((after_tab - before).abs() < 1.0, "Tab で表示が動かないこと");

        press_nav_key(&[], VK_DOWN)?;
        wait_for_late_effects();
        let after_key = scroll.VerticalOffset().expect("位置");
        assert!(
            (after_key - before).abs() <= height + 1.0,
            "次のキーで表示が飛ばないこと: {before} → {after_key}"
        );
        assert_eq_soon!(list.selection(), [focused + 1], "その行から続くこと");
        Some(())
    }));
    // SAFETY: 引数は値だけ。
    let _ = unsafe { SetCursorPos(pointer.x, pointer.y) };
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A list out of view in the `Scroll` around it comes into view when keys bring the focus
/// into it. Focus changes do not scroll a list that scrolls itself, and that must not keep
/// the outer `Scroll` from showing where the focus went.
fn list_tab_shows_the_row_in_the_outer_scroll(ui: &Ui) -> Result<()> {
    outer_scroll_scenario(ui, &outer_scroll_list(ui)?)
}

fn outer_scroll_list(ui: &Ui) -> Result<naui_windows::List> {
    let list = ui.list()?;
    list.set_items(&naui_core::ListItem::list(
        (0..1_000).map(|index| format!("行 {index}")),
    ));
    list.set_sizing(Sizing::fixed(240.0, 160.0));
    Ok(list)
}

/// [`list_tab_shows_the_row_in_the_outer_scroll`] on a `Table`.
fn table_tab_shows_the_row_in_the_outer_scroll(ui: &Ui) -> Result<()> {
    outer_scroll_scenario(ui, &outer_scroll_table(ui)?)
}

fn outer_scroll_table(ui: &Ui) -> Result<naui_windows::Table> {
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    table.set_row_builder(1_000, |index| {
        Ok(naui_windows::TableCells::new().text(format!("行 {index}")))
    });
    table.set_sizing(Sizing::fixed(240.0, 160.0));
    Ok(table)
}

/// An app may move the focus itself, from the click of a button. XAML then moves it in the
/// `Pointer` state, as a click in the list would, and it lands on a row out of view in a list
/// that never had the focus. naui moving it on to a row in view must not hide that it came
/// from outside.
fn list_focus_previous_from_a_click_shows_the_row_in_the_outer_scroll(ui: &Ui) -> Result<()> {
    outer_scroll_click_scenario(ui, &outer_scroll_list(ui)?)
}

/// [`list_focus_previous_from_a_click_shows_the_row_in_the_outer_scroll`] on a `Table`.
fn table_focus_previous_from_a_click_shows_the_row_in_the_outer_scroll(ui: &Ui) -> Result<()> {
    outer_scroll_click_scenario(ui, &outer_scroll_table(ui)?)
}

fn outer_scroll_click_scenario(ui: &Ui, list: &(impl RowsForInput + Widget)) -> Result<()> {
    use windows::Foundation::Point as XamlPoint;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

    let (window, outer, _, after) = outer_scroll_window(ui, list)?;
    let moved = Rc::new(Cell::new(false));
    {
        let window = window.clone();
        let moved = moved.clone();
        after.on_click(move || moved.set(window.focus_previous()));
    }
    run_shown_for_input(&window, list, |hwnd, list| {
        let settle = || pump_until(Duration::from_millis(500), || false);
        let corner = |element: &FrameworkElement, to: Option<&UIElement>, x: f32, y: f32| {
            element
                .TransformToVisual(to)
                .and_then(|to| to.TransformPoint(XamlPoint { X: x, Y: y }))
                .expect("位置")
        };
        let frame = native::<UIElement>(&outer);
        let button = native::<FrameworkElement>(&after);
        let list_bottom = || {
            let list = native::<FrameworkElement>(list);
            let height = list.ActualHeight().expect("高さ") as f32;
            corner(&list, Some(&frame), 0.0, height).Y
        };
        // フォーカスの行の下端。行に無ければ `None`。
        let row_bottom = || {
            let row = built_list_row(list, focused_list_row(list)?)?;
            let height = row.ActualHeight().ok()? as f32;
            Some(corner(&row.cast().ok()?, Some(&frame), 0.0, height).Y)
        };
        list.scroll_to_row(500);
        settle();
        let inner_before = list.scroller().VerticalOffset().expect("位置");
        let top = f64::from(corner(&button, Some(&frame), 0.0, 0.0).Y);
        outer.scroll_to(0.0, outer.metrics().y + top);
        settle();
        assert!(list_bottom() <= 1.0, "一覧が上へ隠れていること");

        let at = corner(&button, None, 12.0, 12.0);
        // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        let mut point = POINT {
            x: (at.X * scale) as i32,
            y: (at.Y * scale) as i32,
        };
        if !foreground_is_ours() {
            println!("     (前面を取られたので、確かめずに通す)");
            return None;
        }
        // SAFETY: `point` はこの関数の中で生きている。ほかの引数は値だけ。
        unsafe {
            let _ = ClientToScreen(hwnd, &mut point);
            let _ = SetCursorPos(point.x, point.y);
        }
        pump_until(Duration::from_millis(150), || false);
        send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
        send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
        pump_until(Duration::from_secs(3), || {
            row_bottom().is_some_and(|bottom| bottom > 1.0)
        });
        settle();
        assert!(moved.get(), "クリックで focus_previous が移すこと");
        assert!(
            row_bottom().is_some_and(|bottom| bottom > 1.0),
            "フォーカスの行が外側の Scroll で見えること: 行 {:?} の下端 {:?}",
            focused_list_row(list),
            row_bottom()
        );
        let inner_after = list.scroller().VerticalOffset().expect("位置");
        assert!(
            (inner_after - inner_before).abs() < 1.0,
            "一覧の中の位置は変わらないこと: {inner_before} → {inner_after}"
        );
        Some(())
    })
}

/// A window with `list` far down a `Scroll`, and the buttons right before and after it in
/// the Tab order.
fn outer_scroll_window(
    ui: &Ui,
    list: &impl Widget,
) -> Result<(
    naui_windows::Window,
    naui_windows::Scroll,
    naui_windows::Button,
    naui_windows::Button,
)> {
    let window = ui.window("外側の Scroll と Tab", 320.0, 320.0)?;
    let outer = ui.scroll()?;
    let stack = ui.stack(Orientation::Vertical)?;
    let before = ui.button("手前")?;
    let after = ui.button("すぐ後ろ")?;
    let filler = |count: usize| -> Result<()> {
        for index in 0..count {
            stack.append(&ui.label(&format!("間の文字 {index}"))?);
        }
        Ok(())
    };
    stack.append(&before);
    filler(20)?;
    stack.append(list);
    stack.append(&after);
    filler(20)?;
    outer.set_child(&stack);
    outer.set_sizing(Sizing::fill());
    window.set_child(&outer);
    Ok((window, outer, before, after))
}

fn outer_scroll_scenario(ui: &Ui, list: &(impl RowsForInput + Widget)) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::Control;
    use naui_winui3::Microsoft::UI::Xaml::FocusState;
    use windows::Foundation::Point as XamlPoint;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_SHIFT, VK_TAB};

    let (window, outer, before, after) = outer_scroll_window(ui, list)?;

    run_shown_for_input(&window, list, |hwnd, list| {
        let inner = list.scroller();
        let settle = || pump_until(Duration::from_millis(500), || false);
        let inner_offset = || inner.VerticalOffset().expect("位置");
        // 外側の表示領域の上端から測った、要素の上端と下端。
        let span = |element: &FrameworkElement| {
            let top = element
                .TransformToVisual(&native::<UIElement>(&outer))
                .and_then(|to| to.TransformPoint(XamlPoint { X: 0.0, Y: 0.0 }))
                .expect("位置");
            let top = f64::from(top.Y);
            (top, top + element.ActualHeight().expect("高さ"))
        };
        let list_span = || span(&native::<FrameworkElement>(list));
        let viewport = outer.metrics().viewport_height;
        // 行の一部は一覧の中でも切れていることがある。外側が見せるのは残りの部分。
        let row_in_view = || {
            let (inner_top, inner_bottom) =
                span(&inner.cast::<FrameworkElement>().expect("ScrollViewer"));
            focused_list_row(list)
                .and_then(|index| built_list_row(list, index))
                .and_then(|row| row.cast::<FrameworkElement>().ok())
                .is_some_and(|row| {
                    let (top, bottom) = span(&row);
                    let (top, bottom) = (top.max(inner_top), bottom.min(inner_bottom));
                    bottom > top && top > -1.0 && bottom < viewport + 1.0
                })
        };
        let focus = |button: &naui_windows::Button| {
            let _ = native::<XamlButton>(button).Focus(FocusState::Keyboard);
            pump_until(FOCUS_TIMEOUT, || {
                native::<Control>(button).FocusState() != Ok(FocusState::Unfocused)
            });
            settle();
        };

        list.scroll_to_row(500);
        settle();
        list.set_selection(&[3]);
        let inner_before = inner_offset();
        let entered = |what: &str| -> Option<()> {
            pump_until(Duration::from_secs(3), row_in_view);
            settle();
            let Some(row) = focused_list_row(list) else {
                println!("     (Tab で行へ入らない環境なので、確かめずに通す)");
                return None;
            };
            assert!(
                row_in_view(),
                "{what}: フォーカスの行 {row} が外側の Scroll で見えること: 一覧 {:?} 表示領域の高さ {viewport}",
                list_span()
            );
            assert!(
                (inner_offset() - inner_before).abs() < 1.0,
                "{what}: 一覧の中の位置は変わらないこと: {inner_before} → {}",
                inner_offset()
            );
            assert_eq!(list.selection(), [3], "{what}: 選択は変わらないこと");
            Some(())
        };

        // 下へスクロールして一覧を見えなくし、すぐ後ろのボタンから戻る。
        focus(&after);
        let (top, _) = span(&native::<FrameworkElement>(&after));
        outer.scroll_to(0.0, outer.metrics().y + top);
        settle();
        assert!(
            list_span().1 <= 1.0,
            "一覧が上へ隠れていること: {:?}",
            list_span()
        );
        press_nav_key(&[VK_SHIFT], VK_TAB)?;
        entered("Shift+Tab")?;

        // 上からも同じ。
        focus(&before);
        outer.scroll_to(0.0, 0.0);
        settle();
        assert!(
            list_span().0 >= viewport,
            "一覧が下へ隠れていること: {:?}",
            list_span()
        );
        press_nav_key(&[], VK_TAB)?;
        entered("Tab")?;

        // 行を組み立て直すとフォーカスを付け直すが、キーで移ったのではないので引き戻さない。
        // 外側が少し動くことはある: 行が無い間に XAML が後ろのボタンへフォーカスを移し、
        // それを見せようとする。
        let away = outer.metrics().y + list_span().1 + 20.0;
        outer.scroll_to(0.0, away);
        settle();
        assert!(
            list_span().1 <= 1.0,
            "一覧が上へ隠れていること: {:?}",
            list_span()
        );
        list.refresh();
        settle();
        assert!(
            !row_in_view(),
            "refresh でフォーカスの行まで戻らないこと: {:?}",
            list_span()
        );

        // 見えなくなった一覧の中でキーを押すと、移った先の行を見せる。
        if let Some(row) = focused_list_row(list) {
            press_nav_key(&[], VK_DOWN)?;
            pump_until(Duration::from_secs(3), row_in_view);
            assert_eq!(list.selection(), [row + 1], "↓: 次の行を選ぶこと");
            assert!(
                row_in_view(),
                "↓: 移った先の行が見えること: {:?}",
                list_span()
            );
        } else {
            panic!("refresh のあともフォーカスは行にあること");
        }

        // 端で半分隠れた行をクリックしても、外側は動かない。
        focus(&after);
        let half_hidden = (inner_offset() / list.row_height()).ceil() as usize;
        let row = built_list_row(list, half_hidden).expect("一覧の中で見えている最初の行");
        let (top, bottom) = span(&row.cast::<FrameworkElement>().expect("行"));
        outer.scroll_to(0.0, outer.metrics().y + (top + bottom) / 2.0);
        settle();
        let clicked_at = outer.metrics().y;
        for index in [half_hidden + 1, half_hidden] {
            let press = || {
                use windows::Win32::UI::Input::KeyboardAndMouse::{
                    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
                };
                send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
                send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
            };
            for _ in 0..3 {
                aim_at_row_spot(hwnd, list, index, 40.0, 0.9)?;
                press();
                pump_until(Duration::from_secs(1), || list.selection() == [index]);
                if list.selection() == [index] {
                    break;
                }
            }
            settle();
            assert_eq!(list.selection(), [index], "クリックした行を選ぶこと");
            assert!(
                (outer.metrics().y - clicked_at).abs() < 1.0,
                "クリックで外側が動かないこと: {clicked_at} → {}",
                outer.metrics().y
            );
        }
        Some(())
    })
}

/// [`list_refresh_inside_the_builder_starts_over`] on a `Table`.
fn table_refresh_inside_the_builder_starts_over(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;

    let window = ui.window("表の組み立て中の refresh", 240.0, 160.0)?;
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    let version = Rc::new(Cell::new(1));
    let refresh_once = Rc::new(Cell::new(false));
    {
        let inside = table.clone();
        let version = version.clone();
        let refresh_once = refresh_once.clone();
        table.set_row_builder(1_000, move |index| {
            let built_from = version.get();
            if refresh_once.replace(false) {
                version.set(2);
                inside.refresh();
            }
            Ok(TableCells::new().text(format!("{built_from}:{index}")))
        });
    }
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = table_scroller(&table);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && table.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        refresh_once.set(true);
        table.refresh();
        let items = table.native_list_view().Items().expect("行");
        let count = items.Size().expect("行の数");
        assert!(count > 0, "行があること");
        for slot in 0..count {
            let row = items
                .GetAt(slot)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行");
            let index = AutomationProperties::GetPositionInSet(&row).expect("位置") - 1;
            let text = row
                .Content()
                .and_then(|content| content.cast::<Grid>())
                .and_then(|grid| grid.Children())
                .and_then(|children| children.GetAt(0))
                .and_then(|cell| cell.cast::<TextBlock>())
                .and_then(|cell| cell.Text())
                .unwrap_or_default()
                .to_string();
            assert_eq!(text, format!("2:{index}"), "新しい内容で組み立て直すこと");
        }
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// A `refresh` from inside the builder makes the build under way start over, so no row keeps
/// what it was built from before.
fn list_refresh_inside_the_builder_starts_over(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;

    let window = ui.window("組み立て中の refresh", 240.0, 160.0)?;
    let list = ui.list()?;
    let version = Rc::new(Cell::new(1));
    let refresh_once = Rc::new(Cell::new(false));
    {
        let ui = ui.clone();
        let list_inside = list.clone();
        let version = version.clone();
        let refresh_once = refresh_once.clone();
        list.set_row_builder(1_000, move |index| {
            let built_from = version.get();
            if refresh_once.replace(false) {
                version.set(2);
                list_inside.refresh();
            }
            Ok(ListRow::new(&ui.label(&format!("{built_from}:{index}"))?))
        });
    }
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && list.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        refresh_once.set(true);
        list.refresh();
        let items = list.native_list_view().Items().expect("行");
        let count = items.Size().expect("行の数");
        assert!(count > 0, "行があること");
        for slot in 0..count {
            let row = items
                .GetAt(slot)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行");
            let index = AutomationProperties::GetPositionInSet(&row).expect("位置") - 1;
            let text = row
                .Content()
                .and_then(|content| content.cast::<Grid>())
                .and_then(|host| host.Children())
                .and_then(|children| children.GetAt(0))
                .and_then(|label| label.cast::<TextBlock>())
                .and_then(|label| label.Text())
                .unwrap_or_default()
                .to_string();
            assert_eq!(text, format!("2:{index}"), "新しい内容で組み立て直すこと");
        }
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// [`list_keeps_the_rows_a_failed_build_left`] on a `Table`.
fn table_keeps_the_rows_a_failed_build_left(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use std::collections::HashMap;

    const ROWS: usize = 1_000;
    let window = ui.window("表の組み立ての失敗", 240.0, 160.0)?;
    let table = ui.table()?;
    table.set_columns(&[naui_core::TableColumn::new("名前")]);
    // ほかの親に載っているので、行へは入れられない。
    let holder = ui.stack(Orientation::Vertical)?;
    let outsider = ui.label("外")?;
    holder.append(&outsider);
    let first_bad = Rc::new(Cell::new(usize::MAX));
    let reached = Rc::new(Cell::new(false));
    let labels: Rc<RefCell<HashMap<usize, naui_windows::Label>>> = Rc::default();
    {
        let ui = ui.clone();
        let first_bad = first_bad.clone();
        let reached = reached.clone();
        let labels = labels.clone();
        table.set_row_builder(ROWS, move |index| {
            if index >= first_bad.get() {
                reached.set(true);
                return Ok(TableCells::new().cell(&outsider));
            }
            if let Some(label) = labels.borrow().get(&index) {
                return Ok(TableCells::new().cell(label));
            }
            let label = ui.label(&format!("{index}"))?;
            labels.borrow_mut().insert(index, label.clone());
            Ok(TableCells::new().cell(&label))
        });
    }
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = table_scroller(&table);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && table.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let rows = || table.native_list_view().Items().expect("行");
        let row_at = |slot: u32| {
            rows()
                .GetAt(slot)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行")
        };
        pump_until(Duration::from_millis(500), || false);
        let built_end = rows().Size().expect("行の数") as usize;

        // 窓が動いて増える行で失敗する。窓に残る行があるところまでだけ動かす。
        first_bad.set(built_end);
        table.scroll_to_row(built_end + 1);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || reached.get());
        assert!(reached.get(), "増える行を組み立てようとしたこと");
        pump_until(Duration::from_millis(300), || false);
        let first_kept =
            AutomationProperties::GetPositionInSet(&row_at(0)).expect("位置") as usize - 1;

        // 載せられなかった行は空の行になるので、行が欠けず、番号が順に並ぶ。
        for slot in 0..rows().Size().expect("行の数") {
            assert_eq!(
                AutomationProperties::GetPositionInSet(&row_at(slot)).expect("位置") as usize - 1,
                first_kept + slot as usize,
                "行が欠けないこと"
            );
        }
        assert!(
            built_list_row(&table, built_end).is_some(),
            "失敗した行も行として残ること"
        );

        // 残った行は管理されたままなので、選択が届く。
        table.set_selection(&[first_kept]);
        assert!(
            row_at(0).IsSelected().expect("IsSelected"),
            "失敗のあとも残った行へ選択が届くこと ({first_kept} 行目)"
        );

        // 失敗の原因が無くなると、同じウィジェットの行を組み立て直せる。
        first_bad.set(usize::MAX);
        table.refresh();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            built_list_row(&table, built_end).is_some()
        });
        let count = rows().Size().expect("行の数");
        assert!(count > 0, "行があること");
        for slot in 0..count {
            let row = row_at(slot);
            let index = AutomationProperties::GetPositionInSet(&row).expect("位置") - 1;
            let text = row
                .Content()
                .and_then(|content| content.cast::<Grid>())
                .and_then(|host| host.Children())
                .and_then(|children| children.GetAt(0))
                .and_then(|label| label.cast::<TextBlock>())
                .and_then(|label| label.Text())
                .unwrap_or_default()
                .to_string();
            assert_eq!(text, index.to_string(), "{index} 行目の中身があること");
        }
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// What a widget's own properties say about where it sits: the alignment on both axes
/// and its `Grid` cell (column, row, column span, row span).
type Placement = (HorizontalAlignment, VerticalAlignment, [i32; 4]);

fn placement_of(widget: &dyn Widget) -> Placement {
    let element = native::<FrameworkElement>(widget);
    (
        element.HorizontalAlignment().expect("横の寄せ方"),
        element.VerticalAlignment().expect("縦の寄せ方"),
        [
            Grid::GetColumn(&element).expect("列"),
            Grid::GetRow(&element).expect("行"),
            Grid::GetColumnSpan(&element).expect("列の結合"),
            Grid::GetRowSpan(&element).expect("行の結合"),
        ],
    )
}

/// Takes a widget that is in no container through a `Grid`, a vertical `Stack`, a
/// horizontal `Stack` and a `Grid` again, and notes its placement on the way: before
/// the first, in each one, and after leaving each one.
///
/// Passing on through several containers also checks that none of them keeps a value
/// a previous one left as the one to restore.
fn placements_through_containers(
    ui: &Ui,
    widget: &dyn Widget,
) -> Result<Vec<(&'static str, Placement)>> {
    let mut seen = vec![("どこにも入っていない", placement_of(widget))];
    let grid = ui.grid()?;
    grid.attach(widget, GridCell::new(1, 1));
    seen.push(("Grid のマス", placement_of(widget)));
    grid.remove(GridCell::new(1, 1));
    seen.push(("Grid から外したあと", placement_of(widget)));
    let column = ui.stack(Orientation::Vertical)?;
    column.append(widget);
    seen.push(("縦の Stack", placement_of(widget)));
    column.remove(0);
    seen.push(("縦の Stack から外したあと", placement_of(widget)));
    let row = ui.stack(Orientation::Horizontal)?;
    row.append(widget);
    seen.push(("横の Stack", placement_of(widget)));
    row.remove(0);
    seen.push(("横の Stack から外したあと", placement_of(widget)));
    let grid = ui.grid()?;
    grid.attach(widget, GridCell::new(0, 0));
    seen.push(("もう一度 Grid のマス", placement_of(widget)));
    grid.remove(GridCell::new(0, 0));
    Ok(seen)
}

/// Checks that `moved`, out of a table cell, is placed everywhere as `fresh` is: a
/// widget of the same kind, made for the comparison and never in a table.
fn assert_placed_like_new(
    ui: &Ui,
    moved: &dyn Widget,
    fresh: &dyn Widget,
    what: &str,
) -> Result<()> {
    let moved = placements_through_containers(ui, moved)?;
    let fresh = placements_through_containers(ui, fresh)?;
    for ((stop, moved), (_, fresh)) in moved.iter().zip(&fresh) {
        assert_eq!(
            moved, fresh,
            "{what}: {stop}で新しく作った子と同じ配置になること"
        );
    }
    Ok(())
}

/// A label for the cell checks, given `sizing` if any (`None` leaves it as made).
fn cell_label(ui: &Ui, text: &str, sizing: Option<Sizing>) -> Result<naui_windows::Label> {
    let label = ui.label(text)?;
    if let Some(sizing) = sizing {
        label.set_sizing(sizing);
    }
    Ok(label)
}

/// A table whose columns have the alignments of [`CELL_ALIGNS`].
fn table_with_aligned_columns(ui: &Ui) -> Result<naui_windows::Table> {
    let table = ui.table()?;
    table.set_columns(
        &CELL_ALIGNS
            .iter()
            .map(|&align| naui_core::TableColumn::new(format!("{align:?}")).align(align))
            .collect::<Vec<_>>(),
    );
    Ok(table)
}

const CELL_ALIGNS: [Align; 4] = [Align::End, Align::Start, Align::Fill, Align::Center];

/// What a table cell writes across for a column with `align`.
fn cell_horizontal(align: Align) -> HorizontalAlignment {
    match align {
        Align::Start => HorizontalAlignment::Left,
        Align::Center => HorizontalAlignment::Center,
        Align::End => HorizontalAlignment::Right,
        Align::Fill => HorizontalAlignment::Stretch,
    }
}

/// A widget taken out of a table cell when its row is replaced carries nothing of the
/// cell over: not the column's alignment, not the centering in the row, not the
/// column number (`guide.md`, "Changing and moving widgets after adding").
///
/// The cell writes these on the widget itself, and a `Grid` cell does not write the
/// horizontal alignment again, so the widget of an `End` column used to sit at the
/// right of its next `Grid` cell, and a `Fill` width child of a `Start` column did not
/// stretch.
fn table_cell_child_carries_nothing_over(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let kinds = [
        ("set_sizing なし", None),
        ("Auto", Some(Sizing::new())),
        ("幅 Fill", Some(Sizing::fill_width())),
    ];
    let table = table_with_aligned_columns(ui)?;
    // 行ごとに 1 種類の子を、どの列にも置く。
    let mut cells = Vec::new();
    for (kind, sizing) in kinds {
        let mut row = Vec::new();
        for align in CELL_ALIGNS {
            row.push(cell_label(ui, &format!("{kind} {align:?}"), sizing)?);
        }
        cells.push(row);
    }
    {
        let cells = cells.clone();
        table.set_row_builder(cells.len(), move |index| {
            Ok(cells[index]
                .iter()
                .fold(TableCells::new(), |row, label| row.cell(label)))
        });
    }
    // 行の少ない表は、画面に出さなくても全部の行を組み立てる。
    for (row, (kind, _)) in cells.iter().zip(kinds) {
        for (column, (label, align)) in row.iter().zip(CELL_ALIGNS).enumerate() {
            let (horizontal, vertical, [placed_column, ..]) = placement_of(label);
            assert_eq!(
                horizontal,
                cell_horizontal(align),
                "{kind} の子が {align:?} の列の揃えになること"
            );
            assert_eq!(
                vertical,
                VerticalAlignment::Center,
                "{kind} の子が行の中央にあること"
            );
            assert_eq!(
                placed_column, column as i32,
                "{kind} の子が {column} 列目にあること"
            );
        }
    }

    // 行を差し替えると、前の行の子はセルから出る。
    table.set_row_builder(cells.len(), |index| {
        Ok(TableCells::new().text(format!("行 {index}")))
    });
    for (row, (kind, sizing)) in cells.iter().zip(kinds) {
        for (label, align) in row.iter().zip(CELL_ALIGNS) {
            let fresh = cell_label(ui, "新しい子", sizing)?;
            assert_placed_like_new(ui, label, &fresh, &format!("{kind} の子 ({align:?} の列)"))?;
        }
    }
    Ok(())
}

/// A `set_sizing` on a widget in a table cell keeps the column's alignment and the
/// centering in the row. Once the widget leaves the cell, it is placed as a new widget
/// given that `Sizing`.
fn table_cell_keeps_its_alignment_through_set_sizing(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let table = table_with_aligned_columns(ui)?;
    let labels = CELL_ALIGNS
        .iter()
        .map(|align| ui.label(&format!("{align:?}")))
        .collect::<Result<Vec<_>>>()?;
    {
        let labels = labels.clone();
        table.set_row_builder(1, move |_| {
            Ok(labels
                .iter()
                .fold(TableCells::new(), |row, label| row.cell(label)))
        });
    }
    for (label, align) in labels.iter().zip(CELL_ALIGNS) {
        for sizing in [Sizing::new(), Sizing::fill_width(), Sizing::fill()] {
            label.set_sizing(sizing);
            let (horizontal, vertical, _) = placement_of(label);
            assert_eq!(
                horizontal,
                cell_horizontal(align),
                "{sizing:?} のあとも {align:?} の列の揃えが残ること"
            );
            assert_eq!(
                vertical,
                VerticalAlignment::Center,
                "{sizing:?} のあとも行の中央にあること ({align:?} の列)"
            );
        }
    }
    table.set_row_builder(1, |_| Ok(TableCells::new().text("空")));
    for (label, align) in labels.iter().zip(CELL_ALIGNS) {
        let fresh = cell_label(ui, "新しい子", Some(Sizing::fill()))?;
        assert_placed_like_new(
            ui,
            label,
            &fresh,
            &format!("セルの中で set_sizing した子 ({align:?} の列)"),
        )?;
    }
    Ok(())
}

/// A row that cannot take one of its widgets (it is still in a `Stack`) gives back the
/// widgets it already placed, and writes nothing on the one it could not take.
///
/// The row either fails to build or leaves that cell empty; either way, the widgets
/// end up as checked here once the row is replaced.
fn table_row_refusing_a_widget_leaves_both_as_they_were(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;

    let holder = ui.stack(Orientation::Vertical)?;
    holder.set_align(Align::End);
    let outsider = ui.label("外")?;
    holder.append(&outsider);
    let before = placement_of(&outsider);
    let placed_first = ui.label("先に置く")?;
    let table = ui.table()?;
    table.set_columns(&[
        naui_core::TableColumn::new("先").align(Align::End),
        naui_core::TableColumn::new("外").align(Align::Start),
    ]);
    {
        let placed_first = placed_first.clone();
        let outsider = outsider.clone();
        table.set_row_builder(1, move |_| {
            Ok(TableCells::new().cell(&placed_first).cell(&outsider))
        });
    }
    assert_eq!(
        placement_of(&outsider),
        before,
        "行に入れられなかった子の配置が変わらないこと"
    );
    table.set_row_builder(1, |_| Ok(TableCells::new().text("空")));
    let fresh = ui.label("新しい子")?;
    assert_placed_like_new(
        ui,
        &placed_first,
        &fresh,
        "入れられない子のある行に先に置いた子",
    )?;
    assert_eq!(
        placement_of(&outsider),
        before,
        "行に入れられなかった子の配置が、行を差し替えたあとも変わらないこと"
    );
    assert_eq!(holder.len(), 1, "行に入れられなかった子が Stack に残ること");
    Ok(())
}

/// [`table_cell_child_carries_nothing_over`] for widgets whose row is scrolled out of
/// the rows the table builds, while other rows stay built.
fn table_cell_child_scrolled_out_carries_nothing_over(ui: &Ui) -> Result<()> {
    use naui_windows::TableCells;
    use std::collections::hash_map::Entry;
    use std::collections::HashMap;

    const ROWS: usize = 1_000;
    let window = ui.window("画面外へ出たセル", 240.0, 160.0)?;
    let table = ui.table()?;
    table.set_columns(&[
        naui_core::TableColumn::new("名前").align(Align::End),
        naui_core::TableColumn::new("値").align(Align::Start),
    ]);
    let labels: Rc<RefCell<HashMap<usize, [naui_windows::Label; 2]>>> = Rc::default();
    {
        let ui = ui.clone();
        let labels = labels.clone();
        table.set_row_builder(ROWS, move |index| {
            let mut labels = labels.borrow_mut();
            let [name, value] = match labels.entry(index) {
                Entry::Occupied(built) => built.into_mut(),
                Entry::Vacant(slot) => slot.insert([
                    ui.label(&format!("{index}"))?,
                    cell_label(&ui, "値", Some(Sizing::fill_width()))?,
                ]),
            };
            Ok(TableCells::new().cell(name).cell(value))
        });
    }
    table.set_sizing(Sizing::fill());
    window.set_child(&table);
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        window.show();
        let scroll = table_scroller(&table);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && table.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return Ok(());
        }
        pump_until(Duration::from_millis(500), || false);
        assert!(
            built_list_row(&table, 0).is_some(),
            "先頭の行が組み立ててあること"
        );
        let built_end = table
            .native_list_view()
            .Items()
            .expect("行")
            .Size()
            .expect("行の数") as usize;

        // 窓に残る行があるところまで動かし、先頭の行だけを窓の外へ出す。
        table.scroll_to_row(built_end + 1);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            built_list_row(&table, 0).is_none()
        });
        assert!(
            built_list_row(&table, 0).is_none(),
            "先頭の行が窓の外へ出ること"
        );
        let [name, value] = labels.borrow()[&0].clone();
        let fresh_name = ui.label("新しい子")?;
        assert_placed_like_new(ui, &name, &fresh_name, "End の列から出た子")?;
        let fresh_value = cell_label(ui, "新しい子", Some(Sizing::fill_width()))?;
        assert_placed_like_new(ui, &value, &fresh_value, "Start の列から出た幅 Fill の子")?;
        Ok(())
    }));
    window.close();
    match outcome {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// A failed build leaves the rows in the `ListView` looked after: their selection still
/// shows, and the widgets the app keeps can go into new rows on the next build.
fn list_keeps_the_rows_a_failed_build_left(ui: &Ui) -> Result<()> {
    use naui_windows::ListRow;
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use std::collections::HashMap;

    const ROWS: usize = 1_000;
    let window = ui.window("組み立ての失敗", 240.0, 160.0)?;
    let list = ui.list()?;
    // ほかの親に載っているので、行へは入れられない。
    let holder = ui.stack(Orientation::Vertical)?;
    let outsider = ui.label("外")?;
    holder.append(&outsider);
    let first_bad = Rc::new(Cell::new(usize::MAX));
    let reached = Rc::new(Cell::new(false));
    let labels: Rc<RefCell<HashMap<usize, naui_windows::Label>>> = Rc::default();
    {
        let ui = ui.clone();
        let first_bad = first_bad.clone();
        let reached = reached.clone();
        let labels = labels.clone();
        list.set_row_builder(ROWS, move |index| {
            if index >= first_bad.get() {
                reached.set(true);
                return Ok(ListRow::new(&outsider));
            }
            if let Some(label) = labels.borrow().get(&index) {
                return Ok(ListRow::new(label));
            }
            let label = ui.label(&format!("{index}"))?;
            labels.borrow_mut().insert(index, label.clone());
            Ok(ListRow::new(&label))
        });
    }
    list.set_sizing(Sizing::fill());
    window.set_child(&list);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        window.show();
        let scroll = list_scroller(&list);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            scroll.ViewportHeight().unwrap_or(0.0) > 0.0 && list.row_height() > 0.0
        });
        if scroll.ViewportHeight().unwrap_or(0.0) <= 0.0 {
            println!("     (ScrollViewer に実寸が付かない環境なので、確かめずに通す)");
            return;
        }
        let rows = || list.native_list_view().Items().expect("行");
        let row_at = |slot: u32| {
            rows()
                .GetAt(slot)
                .and_then(|item| item.cast::<ListViewItem>())
                .expect("行")
        };
        let built_end = rows().Size().expect("行の数") as usize;
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            rows().Size().unwrap_or(0) as usize == built_end
        });

        // 窓が動いて増える行で失敗する。窓に残る行があるところまでだけ動かす。
        first_bad.set(built_end);
        list.scroll_to_row(built_end + 1);
        pump_until(SCROLL_LAYOUT_TIMEOUT, || reached.get());
        assert!(reached.get(), "増える行を組み立てようとしたこと");
        let first_kept =
            AutomationProperties::GetPositionInSet(&row_at(0)).expect("位置") as usize - 1;

        // 載せられなかった行は空の行になるので、行が欠けず、番号が順に並ぶ。
        for slot in 0..rows().Size().expect("行の数") {
            assert_eq!(
                AutomationProperties::GetPositionInSet(&row_at(slot)).expect("位置") as usize - 1,
                first_kept + slot as usize,
                "行が欠けないこと"
            );
        }
        assert!(
            built_list_row(&list, built_end).is_some(),
            "失敗した行も行として残ること"
        );

        // 残った行は管理されたままなので、選択が届く。
        list.set_selection(&[first_kept]);
        assert!(
            row_at(0).IsSelected().expect("IsSelected"),
            "失敗のあとも残った行へ選択が届くこと"
        );

        // 失敗の原因が無くなると、同じウィジェットの行を組み立て直せる。
        first_bad.set(usize::MAX);
        list.refresh();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            built_list_row(&list, built_end).is_some()
        });
        let count = rows().Size().expect("行の数");
        assert!(count > 0, "行があること");
        for slot in 0..count {
            let row = row_at(slot);
            let index = AutomationProperties::GetPositionInSet(&row).expect("位置") - 1;
            let text = row
                .Content()
                .and_then(|content| content.cast::<Grid>())
                .and_then(|host| host.Children())
                .and_then(|children| children.GetAt(0))
                .and_then(|label| label.cast::<TextBlock>())
                .and_then(|label| label.Text())
                .unwrap_or_default()
                .to_string();
            assert_eq!(text, index.to_string(), "{index} 行目の中身があること");
        }
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// Runs `f` with the clipboard, putting back the text that was on it afterwards
/// (the cases overwrite it). Anything other than text is lost.
fn with_saved_clipboard(ui: &Ui, f: impl FnOnce()) {
    let clipboard = ui.clipboard();
    let saved = Rc::new(RefCell::new(None));
    clipboard.read_text({
        let saved = saved.clone();
        move |text| *saved.borrow_mut() = Some(text)
    });
    pump_until(Duration::from_secs(5), || saved.borrow().is_some());
    let outcome = catch_unwind(AssertUnwindSafe(f));
    if let Some(Some(text)) = saved.borrow_mut().take() {
        let done = Rc::new(Cell::new(false));
        clipboard.set_text(&text, {
            let done = done.clone();
            move |_| done.set(true)
        });
        pump_until(Duration::from_secs(5), || done.get());
    }
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

/// Reads with `read_image` and waits for the result.
fn read_clipboard_image(ui: &Ui) -> Option<naui_core::Bitmap> {
    let read = Rc::new(RefCell::new(None));
    ui.clipboard().read_image({
        let read = read.clone();
        move |image| *read.borrow_mut() = Some(image)
    });
    assert!(read.borrow().is_none(), "その場では呼ばない");
    pump_until(Duration::from_secs(5), || read.borrow().is_some());
    let result = read.borrow_mut().take();
    result.expect("読んだ結果が届く")
}

/// Calls `f` until it does not fail because another program has the clipboard open.
/// The clipboard history of Windows opens it right after every write, and only one
/// program at a time can. Any other error fails the case.
fn when_clipboard_is_free<T>(mut f: impl FnMut() -> windows_core::Result<T>) -> T {
    let mut result = None;
    pump_until(Duration::from_secs(5), || {
        let tried = f();
        let busy = matches!(&tried, Err(error) if error.code() == CLIPBRD_E_CANT_OPEN);
        result = Some(tried);
        !busy
    });
    result.expect("呼んだ").expect("クリップボードを使える")
}

/// Has the clipboard open on another thread for a while, like another program does.
/// Returns once it is open.
fn hold_clipboard(time: Duration) -> std::thread::JoinHandle<()> {
    let (opened, wait) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        // SAFETY: 窓を渡さずに開き、同じスレッドで閉じる。
        unsafe {
            while OpenClipboard(None).is_err() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = opened.send(());
            std::thread::sleep(time);
            let _ = CloseClipboard();
        }
    });
    wait.recv().expect("開けた");
    holder
}

/// Another program having the clipboard open must not look like an empty clipboard
/// or make a write fail.
fn clipboard_waits_for_other_programs(ui: &Ui) -> Result<()> {
    const HELD: Duration = Duration::from_millis(200);
    let read_text = || {
        let read = Rc::new(RefCell::new(None));
        ui.clipboard().read_text({
            let read = read.clone();
            move |text| *read.borrow_mut() = Some(text)
        });
        pump_until(Duration::from_secs(5), || read.borrow().is_some());
        let text = read.borrow_mut().take();
        text.expect("読んだ結果が届く")
    };
    with_saved_clipboard(ui, || {
        let results = Rc::new(RefCell::new(Vec::new()));
        let note = |name: &'static str| {
            let results = results.clone();
            move |result: Result<()>| results.borrow_mut().push((name, result.is_ok()))
        };

        // 開かれている間に 2 つ書くと、待ってから、後に書いたほうが残る。
        let holder = hold_clipboard(HELD);
        ui.clipboard().set_text("先", note("先"));
        ui.clipboard().set_text("後", note("後"));
        pump_until(Duration::from_secs(5), || results.borrow().len() == 2);
        holder.join().expect("閉じた");
        assert_eq!(*results.borrow(), [("先", true), ("後", true)]);
        assert_eq!(read_text().as_deref(), Some("後"), "後の書き込みが残る");

        let holder = hold_clipboard(HELD);
        assert_eq!(read_text().as_deref(), Some("後"), "文字列を待って読む");
        holder.join().expect("閉じた");

        results.borrow_mut().clear();
        let rgba = [255, 0, 0, 128, 0, 0, 255, 255];
        let image = Bitmap::from_pixels(2, 1, &rgba).expect("画素");
        let holder = hold_clipboard(HELD);
        ui.clipboard().set_image(&image, note("画像"));
        pump_until(Duration::from_secs(5), || results.borrow().len() == 1);
        holder.join().expect("閉じた");
        assert_eq!(*results.borrow(), [("画像", true)]);

        let holder = hold_clipboard(HELD);
        let read = read_clipboard_image(ui).expect("画像を待って読む");
        holder.join().expect("閉じた");
        assert_eq!(read.mime(), Some("image/png"), "PNG 形式から読む");
    });
    Ok(())
}

fn clipboard_round_trips_image_pixels(ui: &Ui) -> Result<()> {
    with_saved_clipboard(ui, || {
        // 2 x 1: 半分透けた赤と、不透明な青。Bitmap (CF_DIBV5) からは透明度が
        // 読めないので、PNG 形式から読めたときだけこの画素になる。
        let rgba = [255, 0, 0, 128, 0, 0, 255, 255];
        let image = naui_core::Bitmap::from_pixels(2, 1, &rgba).expect("画素");
        let written = Rc::new(RefCell::new(None));
        ui.clipboard().set_image(&image, {
            let written = written.clone();
            move |result| *written.borrow_mut() = Some(result)
        });
        assert!(
            written.borrow().is_none(),
            "書き込みの結果もその場では呼ばない"
        );
        pump_until(Duration::from_secs(5), || written.borrow().is_some());
        let result = written.borrow_mut().take();
        result.expect("書き込みの結果が届く").expect("書き込めた");

        // ほかのアプリと同じく WinRT から見ても画像が置いてある。履歴などが開いている
        // 間は、中身が空に見えるので、形式がそろうまで見る。
        let has = |format: &HSTRING| {
            windows::ApplicationModel::DataTransfer::Clipboard::GetContent()
                .and_then(|content| content.Contains(format))
                .expect("形式を調べられる")
        };
        let bitmap =
            windows::ApplicationModel::DataTransfer::StandardDataFormats::Bitmap().expect("形式名");
        let mut found = false;
        pump_until(Duration::from_secs(5), || {
            found = has(&bitmap);
            found
        });
        assert!(found, "Bitmap がある");
        pump_until(Duration::from_secs(5), || {
            found = has(&HSTRING::from("PNG"));
            found
        });
        assert!(found, "ペイントやブラウザーが読む PNG 形式もある");

        let read = read_clipboard_image(ui).expect("画像を読める");
        assert_eq!(read.size(), (2, 1));
        assert_eq!(read.mime(), Some("image/png"), "PNG 形式から読む");
        let png = naui_core::media::encode_png(2, 1, &rgba).expect("PNG");
        match read.data() {
            // 置いた PNG がそのまま戻る (クリップボードが末尾を余らせても読めるよう、
            // 先頭が一致すればよい)。
            naui_core::BitmapData::Encoded(bytes) => {
                assert!(bytes.starts_with(&png), "置いた PNG のまま (透明度も残る)")
            }
            naui_core::BitmapData::Pixels(pixels) => {
                panic!("PNG 形式ではなく Bitmap から読んだ: {pixels:?}")
            }
        }
    });
    Ok(())
}

/// Waits for a stream holding `bytes`, at its start.
fn stream_with(ui: &Ui, bytes: &[u8]) -> windows::Storage::Streams::InMemoryRandomAccessStream {
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
    let stream = InMemoryRandomAccessStream::new().expect("ストリーム");
    let writer = DataWriter::CreateDataWriter(&stream).expect("書き手");
    writer.WriteBytes(bytes).expect("書ける");
    let stored = Rc::new(Cell::new(false));
    let operation = writer.StoreAsync().expect("書き出し");
    let flag = stored.clone();
    ui.tasks().spawn(async move {
        let _ = operation.await;
        flag.set(true);
    });
    pump_until(Duration::from_secs(5), || stored.get());
    assert!(stored.get(), "書き出せた");
    writer.DetachStream().expect("切り離せる");
    stream.Seek(0).expect("先頭へ戻せる");
    stream
}

fn clipboard_prefers_the_png_format(ui: &Ui) -> Result<()> {
    use windows::ApplicationModel::DataTransfer::{Clipboard as WinClipboard, DataPackage};
    use windows::Storage::Streams::RandomAccessStreamReference;
    with_saved_clipboard(ui, || {
        // ブラウザーやペイントのように、PNG 形式と Bitmap の両方を置く。Bitmap は
        // 不透明な BMP、PNG 形式は透けた画素なので、どちらから読んだか分かる。
        let png = naui_core::media::encode_png(2, 1, &[0, 255, 0, 64, 0, 0, 0, 0]).expect("PNG");
        let package = DataPackage::new().expect("包み");
        package
            .SetData(
                &HSTRING::from("PNG"),
                &stream_with(ui, &png)
                    .cast::<windows_core::IInspectable>()
                    .expect("IInspectable"),
            )
            .expect("置ける");
        package
            .SetBitmap(
                &RandomAccessStreamReference::CreateFromStream(&stream_with(ui, &bmp_2x1()))
                    .expect("参照"),
            )
            .expect("置ける");
        when_clipboard_is_free(|| WinClipboard::SetContent(&package));
        when_clipboard_is_free(WinClipboard::Flush);

        let read = read_clipboard_image(ui).expect("読める");
        assert_eq!(read.size(), (2, 1));
        match read.data() {
            naui_core::BitmapData::Encoded(bytes) => {
                assert!(bytes.starts_with(&png), "PNG 形式のバイトのまま")
            }
            naui_core::BitmapData::Pixels(pixels) => {
                panic!("PNG 形式ではなく Bitmap から読んだ: {pixels:?}")
            }
        }
    });
    Ok(())
}

fn clipboard_reads_a_bmp_image(ui: &Ui) -> Result<()> {
    use windows::ApplicationModel::DataTransfer::{Clipboard as WinClipboard, DataPackage};
    use windows::Storage::Streams::RandomAccessStreamReference;
    with_saved_clipboard(ui, || {
        // 古いアプリのように、PNG ではなく BMP で置く。
        let stream = stream_with(ui, &bmp_2x1());
        let package = DataPackage::new().expect("包み");
        package
            .SetBitmap(&RandomAccessStreamReference::CreateFromStream(&stream).expect("参照"))
            .expect("置ける");
        when_clipboard_is_free(|| WinClipboard::SetContent(&package));

        let read = read_clipboard_image(ui).expect("BMP でも読める");
        assert_eq!(read.size(), (2, 1));
        assert_eq!(
            read.data(),
            naui_core::BitmapData::Pixels(&[255, 0, 0, 255, 0, 0, 255, 255]),
            "WIC で読み、不透明な画素で返す"
        );
    });
    Ok(())
}

// ------------------------------------------------------------------ トースト

/// The toast's `InfoBar`.
fn info_bar(toast: &naui_windows::Toast) -> InfoBar {
    toast
        .native_element()
        .cast::<InfoBar>()
        .expect("トーストは InfoBar")
}

/// One action goes in `InfoBar.ActionButton`; two or more go in a row in `Content`.
/// Clicking one reports its index, then `on_dismiss`.
fn toast_action_buttons_report_their_index(ui: &Ui) -> Result<()> {
    let window = ui.window("トースト", 360.0, 240.0)?;
    window.set_child(&ui.stack(Orientation::Vertical)?);
    window.show();

    let toast = ui.toast("削除しました")?;
    toast.set_timeout(0.0);
    let seen = Rc::new(RefCell::new(Vec::new()));
    toast.on_action({
        let seen = seen.clone();
        move |index| seen.borrow_mut().push(format!("action {index}"))
    });
    toast.on_dismiss({
        let seen = seen.clone();
        move || seen.borrow_mut().push("dismiss".to_string())
    });
    let bar = info_bar(&toast);

    toast.set_actions(&["元に戻す"]);
    assert!(bar.ActionButton().is_ok(), "1 つなら ActionButton に置く");
    assert!(bar.Content().is_err(), "Content は空");

    toast.set_actions(&["元に戻す", "開く"]);
    assert!(
        bar.ActionButton().is_err(),
        "2 つ以上は ActionButton に置かない"
    );
    let row = bar
        .Content()
        .and_then(|content| content.cast::<StackPanel>())
        .expect("Content に並べた StackPanel");
    let children = row.Children().expect("ボタンの並び");
    assert_eq!(children.Size().expect("数"), 2);

    toast.show();
    assert!(toast.is_visible());

    // ボタンの並びは面の内側に収まる。InfoBar は Content の終わり側と下に余白を
    // 持たないので、何もしないとボタンが面の右端と下端に接する。
    let laid_out =
        || row.ActualWidth().unwrap_or(0.0) > 0.0 && bar.ActualWidth().unwrap_or(0.0) > 0.0;
    pump_until(SCROLL_LAYOUT_TIMEOUT, laid_out);
    if laid_out() {
        let origin = row
            .TransformToVisual(&bar)
            .and_then(|transform| {
                transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
            })
            .expect("面から見たボタンの並びの位置");
        let end_gap = bar.ActualWidth().unwrap_or(f64::NAN)
            - (f64::from(origin.X) + row.ActualWidth().unwrap_or(f64::NAN));
        let bottom_gap = bar.ActualHeight().unwrap_or(f64::NAN)
            - (f64::from(origin.Y) + row.ActualHeight().unwrap_or(f64::NAN));
        assert!(end_gap >= 15.5, "終わり側に余白がある: {end_gap}");
        assert!(bottom_gap >= 15.5, "下に余白がある: {bottom_gap}");
    } else {
        println!("     (実寸が付かない環境なので、ボタンの並びの余白は確かめずに通す)");
    }

    automation::invoke(&children.GetAt(1).expect("2 つ目のボタン"));
    assert_eq!(*seen.borrow(), ["action 1", "dismiss"]);
    assert!(!toast.is_visible(), "押すと消える");

    toast.set_actions::<&str>(&[]);
    assert!(bar.ActionButton().is_err() && bar.Content().is_err());
    window.close();
    Ok(())
}

/// A toast shown while another is up waits its turn; `High` comes up at once and
/// puts the current one back at the front. None of this is notified.
fn toast_waits_its_turn_and_high_comes_up_at_once(ui: &Ui) -> Result<()> {
    let window = ui.window("トースト", 360.0, 240.0)?;
    window.set_child(&ui.stack(Orientation::Vertical)?);
    window.show();

    let dismissed = Rc::new(Cell::new(0));
    let make = |message: &str| -> Result<_> {
        let toast = ui.toast(message)?;
        toast.set_timeout(0.0);
        toast.on_dismiss({
            let dismissed = dismissed.clone();
            move || dismissed.set(dismissed.get() + 1)
        });
        Ok(toast)
    };
    let first = make("1 つめ")?;
    let second = make("2 つめ")?;
    let urgent = make("急ぎ")?;
    urgent.set_priority(naui_core::ToastPriority::High);

    first.show();
    second.show();
    assert!(first.is_visible());
    assert!(second.is_queued() && !second.is_visible(), "後のものは並ぶ");
    assert!(
        !info_bar(&second).IsOpen().expect("IsOpen"),
        "並んでいる間は開かない"
    );

    urgent.show();
    assert!(urgent.is_visible(), "High はすぐ出る");
    assert!(first.is_queued(), "前のものは列の先頭へ戻る");

    urgent.dismiss();
    assert!(first.is_visible(), "割り込まれたものが先に戻る");
    first.dismiss();
    assert!(second.is_visible() && info_bar(&second).IsOpen().expect("IsOpen"));
    second.dismiss();
    assert_eq!(dismissed.get(), 0, "アプリ自身の操作は通知しない");
    window.close();
    Ok(())
}

/// Each position becomes the `InfoBar`'s alignment in the layer it is overlaid on.
fn toast_positions_become_the_alignment(ui: &Ui) -> Result<()> {
    let window = ui.window("トースト", 360.0, 240.0)?;
    window.set_child(&ui.stack(Orientation::Vertical)?);
    window.show();

    let toast = ui.toast("ここ")?;
    toast.set_timeout(0.0);
    let bar = info_bar(&toast);
    for position in naui_core::ToastPosition::ALL {
        toast.set_position(position);
        toast.show();
        let vertical = if position.is_top() {
            VerticalAlignment::Top
        } else {
            VerticalAlignment::Bottom
        };
        let horizontal = match position.align() {
            Align::Start => HorizontalAlignment::Left,
            Align::End => HorizontalAlignment::Right,
            _ => HorizontalAlignment::Center,
        };
        assert_eq!(
            bar.VerticalAlignment().expect("縦"),
            vertical,
            "{position:?}"
        );
        assert_eq!(
            bar.HorizontalAlignment().expect("横"),
            horizontal,
            "{position:?}"
        );
        toast.dismiss();
    }
    window.close();
    Ok(())
}

/// A toast left on screen in a window closed with `Window::close` does not hold up
/// the queue: the next one shown takes its place, without notifying.
fn toast_in_a_closed_window_gives_way(ui: &Ui) -> Result<()> {
    let old = ui.window("閉じる窓", 360.0, 240.0)?;
    old.set_child(&ui.stack(Orientation::Vertical)?);
    old.show();
    let stuck = ui.toast("閉じた窓のトースト")?;
    stuck.set_timeout(0.0);
    let dismissed = Rc::new(Cell::new(0));
    stuck.on_dismiss({
        let dismissed = dismissed.clone();
        move || dismissed.set(dismissed.get() + 1)
    });
    stuck.show();
    assert!(stuck.is_visible());
    old.close();

    let new = ui.window("新しい窓", 360.0, 240.0)?;
    new.set_child(&ui.stack(Orientation::Vertical)?);
    new.show();
    let next = ui.toast("新しい窓のトースト")?;
    next.set_timeout(0.0);
    next.show();
    assert!(next.is_visible(), "並ばずに出る");
    assert!(
        !stuck.is_visible() && !stuck.is_queued(),
        "残ったものは外れる"
    );
    assert_eq!(dismissed.get(), 0, "外しても通知は届かない");
    next.dismiss();
    new.close();
    Ok(())
}

// ------------------------------------------------------- テスト用の操作

/// `click_action` clicks the toast's own button (one in `ActionButton`, two or more
/// in `Content`), so `on_action` and `on_dismiss` arrive before it returns. Nothing
/// happens while it is not on screen or for an index without a button, including
/// one left over from a longer list (the buttons are kept for reuse).
fn toast_click_action_presses_the_button(ui: &Ui) -> Result<()> {
    let window = ui.window("トースト", 360.0, 240.0)?;
    window.set_child(&ui.stack(Orientation::Vertical)?);
    window.show();

    let toast = ui.toast("削除しました")?;
    toast.set_timeout(0.0);
    let seen = Rc::new(RefCell::new(Vec::new()));
    toast.on_action({
        let seen = seen.clone();
        move |index| seen.borrow_mut().push(format!("action {index}"))
    });
    toast.on_dismiss({
        let seen = seen.clone();
        move || seen.borrow_mut().push("dismiss".to_string())
    });

    // ボタン 1 つは InfoBar の ActionButton の枠に入る。
    toast.set_actions(&["元に戻す"]);
    toast.click_action(0);
    assert!(seen.borrow().is_empty(), "出す前は何もしない");
    toast.show();
    assert!(toast.is_visible());
    toast.click_action(1);
    assert!(seen.borrow().is_empty(), "無い番号は何もしない");
    assert!(toast.is_visible(), "無い番号では消えない");
    toast.click_action(0);
    assert_eq!(*seen.borrow(), ["action 0", "dismiss"], "その場で届く");
    assert!(!toast.is_visible(), "押すと消える");
    toast.click_action(0);
    assert_eq!(seen.borrow().len(), 2, "消えた後は何もしない");

    // 2 つ以上は Content の並びに入る。
    seen.borrow_mut().clear();
    toast.set_actions(&["元に戻す", "開く"]);
    toast.show();
    toast.click_action(1);
    assert_eq!(*seen.borrow(), ["action 1", "dismiss"]);
    assert!(!toast.is_visible());

    // 減らした後は、取っておいた 2 つ目のボタンが残っていても押さない。
    seen.borrow_mut().clear();
    toast.set_actions(&["元に戻す"]);
    toast.show();
    toast.click_action(1);
    assert!(seen.borrow().is_empty(), "減らした後の古い番号は押さない");
    assert!(toast.is_visible());

    // on_action の中から出し直しても、1 度しか知らせない。
    let again = Rc::new(Cell::new(false));
    toast.on_action({
        let seen = seen.clone();
        let toast = toast.clone();
        let again = again.clone();
        move |index| {
            seen.borrow_mut().push(format!("action {index}"));
            if !again.replace(true) {
                toast.show();
            }
        }
    });
    toast.click_action(0);
    assert_eq!(*seen.borrow(), ["action 0", "dismiss"]);
    assert!(
        toast.is_visible(),
        "on_action の中で出し直したものは出ている"
    );
    toast.dismiss();
    window.close();
    Ok(())
}

/// `request_close` asks `on_close_request` as the close button does: `KeepOpen`
/// leaves it open, anything else closes that window alone (the real close button's
/// `Closing` winds the whole UI down, which would stop the remaining cases). It does
/// nothing before the window is shown or after it has closed.
fn window_request_close_asks_first(ui: &Ui) -> Result<()> {
    use naui_core::CloseResponse;

    let window = ui.window("閉じる確認", 320.0, 200.0)?;
    window.set_child(&ui.label("中身")?);
    let asked = Rc::new(Cell::new(0));
    let answer = Rc::new(Cell::new(CloseResponse::KeepOpen));
    window.on_close_request({
        let asked = asked.clone();
        let answer = answer.clone();
        move || {
            asked.set(asked.get() + 1);
            answer.get()
        }
    });
    window.show();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        pump_until(POPOVER_TIMEOUT, || window.is_visible());
        let shown = window.is_visible();
        window.request_close();
        assert_eq!(asked.get(), 1, "閉じる前に聞く");
        if shown {
            assert!(window.is_visible(), "KeepOpen なら閉じない");
        } else {
            println!("     (窓が見える状態にならない環境なので、残ったことは確かめずに通す)");
        }

        answer.set(CloseResponse::Close);
        window.request_close();
        assert_eq!(asked.get(), 2);
        assert!(!window.is_visible(), "Close なら閉じる");
    }));
    // 途中で落ちても窓を残さない (残すと終わりの `Application::Exit` のあとも終わらない)。
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }

    // ほかの窓とアプリはそのまま動く (畳まれていれば、ここで窓を作れない)。
    let other = ui.window("次の窓", 320.0, 200.0)?;
    other.set_child(&ui.label("まだ動く")?);
    other.show();
    other.request_close();
    let closed = !other.is_visible();
    other.close();
    assert!(closed, "on_close_request が無ければ閉じる");
    Ok(())
}

/// `drop_files` routes through the same walk as a real drop, starting from the
/// widget's element: the widget's own `on_file_drop`, else the nearest enclosing
/// widget's (also through a `ScrollViewer`, whose template may not be applied in
/// windows nothing draws), else the window's. The files arrive as given.
fn drop_files_goes_where_a_real_drop_would(ui: &Ui) -> Result<()> {
    use naui_core::FileEntry;

    let window = ui.window("ファイルの受け取り", 360.0, 320.0)?;
    let outer = ui.stack(Orientation::Vertical)?;
    let inner = ui.stack(Orientation::Vertical)?;
    let own = ui.label("自分で受ける")?;
    let plain = ui.label("親が受ける")?;
    let loose = ui.label("窓が受ける")?;
    let framed = ui.stack(Orientation::Vertical)?;
    let scroll = ui.scroll()?;
    let deep = ui.label("スクロールの中")?;
    inner.append(&own);
    inner.append(&plain);
    scroll.set_child(&deep);
    framed.append(&scroll);
    outer.append(&inner);
    outer.append(&loose);
    outer.append(&framed);
    window.set_child(&outer);

    let seen = Rc::new(RefCell::new(Vec::<(&'static str, Vec<String>)>::new()));
    let record = |who: &'static str| {
        let seen = seen.clone();
        move |files: &[FileEntry]| {
            let names = files.iter().map(|file| file.name().to_string()).collect();
            seen.borrow_mut().push((who, names));
        }
    };
    own.on_file_drop(record("own"));
    inner.on_file_drop(record("inner"));
    framed.on_file_drop(record("framed"));
    window.on_file_drop(record("window"));
    let stray = ui.label("どこにも無い")?;
    let files = [
        FileEntry::from_path(r"C:\naui\a.txt"),
        FileEntry::from_path(r"C:\naui\b.png"),
    ];
    window.show();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        pump_until(POPOVER_TIMEOUT, || window.is_visible());

        let names = || vec!["a.txt".to_string(), "b.png".to_string()];
        let delivered = |widget: &dyn Fn(&[FileEntry])| {
            seen.borrow_mut().clear();
            widget(&files);
            seen.borrow().clone()
        };
        assert_eq!(
            delivered(&|files| own.drop_files(files)),
            [("own", names())],
            "自分の受け口"
        );
        assert_eq!(
            delivered(&|files| plain.drop_files(files)),
            [("inner", names())],
            "受け口のある親"
        );
        assert_eq!(
            delivered(&|files| inner.drop_files(files)),
            [("inner", names())],
            "コンテナ自身の受け口"
        );
        assert_eq!(
            delivered(&|files| deep.drop_files(files)),
            [("framed", names())],
            "スクロールの中からも親へ"
        );
        assert_eq!(
            delivered(&|files| loose.drop_files(files)),
            [("window", names())],
            "誰も受けなければ窓"
        );
        assert_eq!(
            delivered(&|files| outer.drop_files(files)),
            [("window", names())],
            "窓の中身そのものも窓へ"
        );
        assert_eq!(
            delivered(&|files| window.drop_files(files)),
            [("window", names())],
            "窓へ直接"
        );
        assert!(
            delivered(&|_| own.drop_files(&[])).is_empty(),
            "空なら何もしない"
        );
        assert!(
            delivered(&|_| window.drop_files(&[])).is_empty(),
            "窓でも空なら何もしない"
        );

        // 窓に置いていないウィジェットは、自分の受け口だけが受ける。
        assert!(
            delivered(&|files| stray.drop_files(files)).is_empty(),
            "受け口も窓も無ければ何もしない"
        );
        stray.on_file_drop(record("stray"));
        assert_eq!(
            delivered(&|files| stray.drop_files(files)),
            [("stray", names())]
        );
    }));
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }

    // 受け口の無い窓へは何も届かない。
    let bare = ui.window("受け口の無い窓", 320.0, 200.0)?;
    let label = ui.label("中身")?;
    bare.set_child(&label);
    bare.show();
    seen.borrow_mut().clear();
    bare.drop_files(&files);
    label.drop_files(&files);
    let nothing = seen.borrow().is_empty();
    bare.close();
    assert!(nothing, "受け口が無ければ何も届かない");
    Ok(())
}

/// `send_pointer` and `send_wheel` call the closures directly with the event as
/// given; a `Wheel` event sent with `send_pointer` goes to `on_wheel`.
fn canvas_send_pointer_reaches_the_handlers(ui: &Ui) -> Result<()> {
    use naui_core::{EventResponse, Modifiers, PointerButton, PointerEvent, PointerPhase};

    let canvas = ui.canvas()?;
    let down = PointerEvent::new(PointerPhase::Down, Point::new(12.0, 34.0))
        .button(Some(PointerButton::Secondary))
        .modifiers(Modifiers {
            shift: true,
            ..Modifiers::default()
        });
    let wheel = PointerEvent::wheel(Point::new(5.0, 6.0), 0.0, 48.0);
    // ハンドラが無くても何も起きない。
    canvas.send_pointer(down);
    assert_eq!(canvas.send_wheel(wheel), EventResponse::Continue);

    let pointers = Rc::new(RefCell::new(Vec::new()));
    let wheels = Rc::new(RefCell::new(Vec::new()));
    canvas.on_pointer({
        let pointers = pointers.clone();
        move |event| pointers.borrow_mut().push(event)
    });
    canvas.on_wheel({
        let wheels = wheels.clone();
        move |event| {
            wheels.borrow_mut().push(event);
            if event.wheel_y > 0.0 {
                EventResponse::Handled
            } else {
                EventResponse::Continue
            }
        }
    });

    let up = PointerEvent::new(PointerPhase::Up, Point::new(-3.0, 1000.0))
        .button(Some(PointerButton::Secondary));
    canvas.send_pointer(down);
    canvas.send_pointer(up);
    assert_eq!(*pointers.borrow(), [down, up], "そのまま届く (面の外でも)");
    assert!(wheels.borrow().is_empty());

    canvas.send_pointer(wheel);
    assert_eq!(*wheels.borrow(), [wheel], "Wheel は on_wheel へ");
    assert_eq!(pointers.borrow().len(), 2, "Wheel は on_pointer へ行かない");

    assert_eq!(canvas.send_wheel(wheel), EventResponse::Handled);
    let back = PointerEvent::wheel(Point::new(5.0, 6.0), 0.0, -48.0);
    assert_eq!(
        canvas.send_wheel(back),
        EventResponse::Continue,
        "on_wheel の答えを返す"
    );
    assert_eq!(wheels.borrow().len(), 3);
    Ok(())
}

/// `choose` records the files and calls `on_select` before returning, without a
/// dialog; an empty list (a cancelled dialog) and a disabled picker do nothing.
fn file_picker_choose_selects_like_the_dialog(ui: &Ui) -> Result<()> {
    use naui_core::FileEntry;

    let picker = ui.file_picker("開く")?;
    let seen = Rc::new(RefCell::new(Vec::<Vec<FileEntry>>::new()));
    picker.on_select({
        let seen = seen.clone();
        move |files| seen.borrow_mut().push(files.to_vec())
    });
    let files = vec![
        FileEntry::from_path(r"C:\naui\a.txt"),
        FileEntry::from_path(r"C:\naui\b.txt"),
    ];

    picker.choose(&[]);
    assert!(seen.borrow().is_empty(), "空は取り消しと同じ");
    assert!(picker.selection().is_empty());

    picker.choose(&files);
    assert_eq!(
        seen.borrow().as_slice(),
        std::slice::from_ref(&files),
        "その場で届く"
    );
    assert_eq!(picker.selection(), files);

    // 通知の中から selection を読める。
    let inside = Rc::new(RefCell::new(Vec::new()));
    picker.on_select({
        let picker = picker.clone();
        let inside = inside.clone();
        move |_| *inside.borrow_mut() = picker.selection()
    });
    let one = vec![FileEntry::from_path(r"C:\naui\c.txt")];
    picker.choose(&one);
    assert_eq!(*inside.borrow(), one, "通知の前に selection が替わる");

    picker.set_enabled(false);
    picker.choose(&files);
    assert_eq!(picker.selection(), one, "無効なら何もしない");
    Ok(())
}

/// `choose` writes the contents to the destination's path as after the dialog and
/// calls `on_save` before returning; no path or a failed write goes to `on_error`.
fn file_saver_choose_writes_like_the_dialog(ui: &Ui) -> Result<()> {
    use naui_core::FileEntry;

    let saver = ui.file_saver("保存")?;
    saver.set_contents(b"naui");
    let saved = Rc::new(RefCell::new(Vec::<FileEntry>::new()));
    let errors = Rc::new(Cell::new(0));
    saver.on_save({
        let saved = saved.clone();
        move |entry| saved.borrow_mut().push(entry.clone())
    });
    saver.on_error({
        let errors = errors.clone();
        move |_| errors.set(errors.get() + 1)
    });

    let dir = std::env::temp_dir().join(format!("naui-file-saver-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時フォルダ");
    let path = dir.join("保存先.txt");
    let _ = std::fs::remove_file(&path);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        saver.choose(&FileEntry::from_path(&path));
        assert_eq!(errors.get(), 0);
        assert_eq!(saved.borrow().len(), 1, "その場で届く");
        assert_eq!(saved.borrow()[0].path(), Some(path.as_path()));
        assert_eq!(std::fs::read(&path).expect("書けた"), b"naui");
        assert_eq!(
            saver
                .destination()
                .and_then(|d| d.path().map(|p| p.to_path_buf())),
            Some(path.clone())
        );

        saver.choose(&FileEntry::from_name("名前だけ.txt"));
        assert_eq!(errors.get(), 1, "パスが無ければ on_error");

        saver.choose(&FileEntry::from_path(
            dir.join("無いフォルダ").join("x.txt"),
        ));
        assert_eq!(errors.get(), 2, "書けなければ on_error");
        assert_eq!(saved.borrow().len(), 1);

        saver.set_enabled(false);
        saver.set_contents(b"changed");
        saver.choose(&FileEntry::from_path(&path));
        assert_eq!(
            std::fs::read(&path).expect("残っている"),
            b"naui",
            "無効なら書かない"
        );
        assert_eq!(
            (saved.borrow().len(), errors.get()),
            (1, 2),
            "無効なら知らせない"
        );
    }));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

/// `check_url` reads a URL as `open_url` does and opens nothing.
fn check_url_reads_without_opening(ui: &Ui) -> Result<()> {
    assert!(ui.check_url("").is_err());
    assert!(ui.check_url("   ").is_err());
    assert!(ui.check_url("not a url").is_err());
    // 開くなら既定のブラウザが立ち上がる。読むだけなので何も出ない。
    assert!(ui.check_url("https://example.com/naui").is_ok());
    assert!(ui.check_url("mailto:someone@example.com").is_ok());
    Ok(())
}

/// Dragging the trailing edge of a heading with the real mouse resizes that column, the
/// `Star` columns share what is left, and the columns never get wider in total than the
/// table (`naui_core::clamp_column_width`, as on macOS and Linux). Pressing the edge does
/// not sort, even over a sortable heading.
///
/// As with the other real-input cases, it passes without checking where the window
/// cannot be brought to the front.
fn table_column_widths_follow_header_drags(ui: &Ui) -> Result<()> {
    use windows::Foundation::Point as XamlPoint;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowThreadProcessId, SetCursorPos, WindowFromPoint,
    };

    let window = ui.window("列の幅のドラッグ", 520.0, 300.0)?;
    let table = ui.table()?;
    let columns = [
        naui_core::TableColumn::new("都市").sortable(true),
        naui_core::TableColumn::new("人口")
            .width(120.0)
            .align(Align::End),
        naui_core::TableColumn::new("面積"),
    ];
    table.set_columns(&columns);
    table.set_rows(&naui_core::TableRow::list([
        ["東京", "13,960,000", "2,194"],
        ["大阪", "8,838,000", "1,905"],
    ]));
    table.set_sizing(Sizing::fill());
    let sorts: Rc<RefCell<Vec<usize>>> = Rc::default();
    table.on_sort({
        let sorts = sorts.clone();
        move |column, _| sorts.borrow_mut().push(column)
    });
    window.set_child(&table);

    let header = table
        .native_element()
        .cast::<Grid>()
        .and_then(|root| root.Children())
        .and_then(|children| children.GetAt(0))
        .and_then(|child| child.cast::<Grid>())
        .expect("見出しの Grid");
    let widths_of = |grid: &Grid| -> Vec<f64> {
        let definitions = grid.ColumnDefinitions().expect("列の定義");
        (0..definitions.Size().unwrap_or(0))
            .map(|i| {
                definitions
                    .GetAt(i)
                    .and_then(|definition| definition.ActualWidth())
                    .unwrap_or(0.0)
            })
            .collect()
    };
    let widths = || {
        pump_until(Duration::from_millis(100), || false);
        widths_of(&header)
    };
    let row_widths = || {
        let item = table
            .native_list_view()
            .Items()
            .and_then(|items| items.GetAt(0))
            .and_then(|item| item.cast::<ListViewItem>())
            .expect("1 行目");
        let grid = item
            .Content()
            .and_then(|content| content.cast::<Grid>())
            .expect("行の Grid");
        widths_of(&grid)
    };
    let room = || {
        let padding = header.Padding().map(|p| p.Left + p.Right).unwrap_or(0.0);
        header.ActualWidth().unwrap_or(0.0) - padding
    };
    let fills = |label: &str, widths: &[f64]| {
        let total: f64 = widths.iter().sum::<f64>() + 12.0 * (widths.len() - 1) as f64;
        assert!(
            (total - room()).abs() < 2.0,
            "{label}: 幅いっぱいを使い、はみ出さない ({widths:?} / {})",
            room()
        );
    };

    let mut pointer = POINT::default();
    // SAFETY: `pointer` はこの関数の中で生きている。
    let _ = unsafe { GetCursorPos(&mut pointer) };
    let scenario = || -> Option<()> {
        window.show();
        pump_until(Duration::from_secs(5), || {
            header.ActualWidth().unwrap_or(0.0) > 0.0 && table.row_height() > 0.0
        });
        if header.ActualWidth().unwrap_or(0.0) <= 0.0 || table.row_height() <= 0.0 {
            println!("     (見出しに実寸が付かない環境なので、確かめずに通す)");
            return None;
        }
        let hwnd = bring_to_front(&window)?;
        pump_until(Duration::from_millis(500), || false);
        // 本物のマウスが届く環境かを、行のクリックで先に確かめる。届かなければ
        // 確かめずに通し、届いたのに幅が変わらなければ落とす。
        first_click_on_list_row(hwnd, &table, 0)?;

        // 列 `index` の末尾の端 (見出しと見出しの間) の画面上の位置。
        let edge = |index: usize| -> Option<POINT> {
            let widths = widths_of(&header);
            let left = header.Padding().map(|p| p.Left).unwrap_or(0.0);
            let x = left + widths[..=index].iter().sum::<f64>() + 12.0 * index as f64 + 4.0;
            let y = header.ActualHeight().unwrap_or(0.0) / 2.0;
            let at = header
                .TransformToVisual(None)
                .and_then(|to| {
                    to.TransformPoint(XamlPoint {
                        X: x as f32,
                        Y: y as f32,
                    })
                })
                .expect("見出しの位置");
            // SAFETY: HWND は window が閉じるまで有効で、UI スレッドから読んでいる。
            let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
            let mut point = POINT {
                x: (at.X * scale) as i32,
                y: (at.Y * scale) as i32,
            };
            // SAFETY: `point` はこの関数の中で生きている。
            let _ = unsafe { ClientToScreen(hwnd, &mut point) };
            let mut owner = 0;
            // SAFETY: `owner` はこの関数の中で生きている。
            unsafe { GetWindowThreadProcessId(WindowFromPoint(point), Some(&mut owner)) };
            if !foreground_is_ours() || owner != std::process::id() {
                println!("     (押す位置がテストのウィンドウの上に無いので、押さずに通す)");
                return None;
            }
            Some(point)
        };
        // 本物のマウスで、列 `index` の端を `dx` (画素) 動かす。
        let drag = |index: usize, dx: i32| -> Option<()> {
            let from = edge(index)?;
            // SAFETY: 引数は値だけ。
            let _ = unsafe { SetCursorPos(from.x, from.y) };
            pump_until(Duration::from_millis(100), || false);
            send_input(mouse_move_to(from));
            send_input(mouse_input(MOUSEEVENTF_LEFTDOWN, 0));
            const STEPS: i32 = 6;
            for step in 1..=STEPS {
                send_input(mouse_move_to(POINT {
                    x: from.x + dx * step / STEPS,
                    y: from.y,
                }));
            }
            send_input(mouse_input(MOUSEEVENTF_LEFTUP, 0));
            pump_until(Duration::from_millis(200), || false);
            Some(())
        };
        // SAFETY: HWND は window が閉じるまで有効。
        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }) / 96.0;
        let px = |logical: f64| (logical * scale).round() as i32;

        let before = widths();
        assert_eq!(before[1], 120.0, "指定した幅: {before:?}");
        fills("はじめ", &before);

        // 幅の無い列を広げると、その列だけが広がり、もう 1 つの幅の無い列が詰める。
        drag(0, px(60.0))?;
        let after = widths();
        assert!(
            (after[0] - (before[0] + 60.0)).abs() < 3.0,
            "掴んだ列が広がる: {before:?} → {after:?}"
        );
        assert_eq!(after[1], 120.0, "幅のある列は動かない: {after:?}");
        fills("広げたあと", &after);
        // 幅の無い列は行の枠の分だけ見出しとずれうるので、`Pixel` の 2 列で比べる。
        assert_eq!(row_widths()[..2], after[..2], "行も見出しと同じ幅になる");
        assert!(
            sorts.borrow().is_empty(),
            "端を押しても並べ替えない: {:?}",
            sorts.borrow()
        );

        // 幅のある列も掴める。掴んだ列はそのまま、幅の無い列が詰める。
        drag(1, px(30.0)).expect("2 回目のドラッグ");
        let next = widths();
        assert!(
            (next[1] - 150.0).abs() < 3.0,
            "幅のある列も広がる: {next:?}"
        );
        assert_eq!(
            next[0], after[0],
            "掴んだあとの列は余りを受け取らない: {next:?}"
        );
        fills("幅のある列を広げたあと", &next);

        // 表より広くはならない。最後の幅の無い列は最小幅まで詰める。
        drag(0, px(1000.0).min(px(room()))).expect("3 回目のドラッグ");
        let wide = widths();
        assert!(
            (wide[2] - naui_core::MIN_COLUMN_WIDTH).abs() < 1.0,
            "残りの列は最小幅まで: {wide:?}"
        );
        fills("広げすぎたあと", &wide);

        // 狭める側も最小幅で止まる。
        drag(0, -px(wide[0])).expect("4 回目のドラッグ");
        let narrow = widths();
        assert!(
            (narrow[0] - naui_core::MIN_COLUMN_WIDTH).abs() < 1.0,
            "最小幅より狭くならない: {narrow:?}"
        );
        fills("狭めたあと", &narrow);
        assert!(sorts.borrow().is_empty(), "並べ替えは起きない");

        // 幅の無い列が 1 つも残らなくても、表からはみ出さない。最後の幅の無い列は
        // すでに残りを全部持っているので、広げようとしても上限のいまの幅で止まり、
        // その幅の `Pixel` の列になる。
        drag(2, px(room())).expect("5 回目のドラッグ");
        let all = widths();
        assert!(
            (all[2] - narrow[2]).abs() < 1.0,
            "最後の列は表の幅で止まる: {narrow:?} → {all:?}"
        );
        let last = header
            .ColumnDefinitions()
            .and_then(|definitions| definitions.GetAt(2))
            .and_then(|definition| definition.Width())
            .expect("最後の列の定義");
        assert_eq!(
            last.GridUnitType,
            GridUnitType::Pixel,
            "掴んだ最後の列は幅の決まった列になる: {last:?}"
        );
        fills("全部の列を掴んだあと", &all);
        assert_eq!(row_widths(), all, "全部の列を掴むと、行も見出しと同じ幅");
        // 全部の列が決まった幅なので、ほかの列を広げようとしても表からはみ出さない。
        drag(0, px(100.0)).expect("6 回目のドラッグ");
        let still = widths();
        assert_eq!(still, all, "広げる余地が無ければ動かない");
        fills("余地の無い列を広げようとしたあと", &still);

        // 列を渡し直すと、ドラッグした幅は捨てて渡した指定に戻る。
        table.set_columns(&columns);
        let reset = widths();
        assert_eq!(reset[1], 120.0, "渡した幅に戻る: {reset:?}");
        assert!((reset[0] - reset[2]).abs() < 1.0, "等分に戻る: {reset:?}");
        Some(())
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let _ = scenario();
    }));
    // SAFETY: 引数は値だけ。
    let _ = unsafe { SetCursorPos(pointer.x, pointer.y) };
    window.close();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    Ok(())
}

// ------------------------------------------------------------ NativeHost

/// How long to wait for XAML to lay out or load a host.
const HOST_TIMEOUT: Duration = Duration::from_secs(3);

/// A `SwapChainPanel` made by XAML itself. naui's projection does not name the type,
/// as a drawing crate's projection would, so it goes through `UIElement`.
fn swap_chain_panel() -> UIElement {
    use naui_winui3::Microsoft::UI::Xaml::Markup::XamlReader;
    XamlReader::Load(&HSTRING::from(
        r#"<SwapChainPanel xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/>"#,
    ))
    .and_then(|object| object.cast::<UIElement>())
    .expect("SwapChainPanel を作れること")
}

fn native_host_places_a_swap_chain_panel(ui: &Ui) -> Result<()> {
    let host = ui.native_host()?;
    host.set_sizing(Sizing::fixed(120.0, 80.0));
    let panel = swap_chain_panel();
    assert!(host.set_hosted_element(Some(&panel)));
    assert!(host
        .hosted_element()
        .is_some_and(|element| element == panel));
    let children = native::<Grid>(&host).Children().expect("Children");
    assert_eq!(children.Size().expect("数"), 1);
    assert!(
        children.GetAt(0).expect("子") == panel,
        "受け皿の子になること"
    );

    let sizes = Rc::new(RefCell::new(Vec::new()));
    host.on_resize({
        let sizes = sizes.clone();
        move |size| sizes.borrow_mut().push(size)
    });
    let attached = Rc::new(RefCell::new(Vec::new()));
    host.on_attach({
        let attached = attached.clone();
        move |value| attached.borrow_mut().push(value)
    });
    assert!(!host.is_attached());
    assert_eq!(host.scale_factor(), 1.0, "窓に入る前は 1");

    let window = ui.window("NativeHost", 240.0, 200.0)?;
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        let stack = ui.stack(Orientation::Vertical)?;
        stack.append(&host);
        window.set_child(&stack);
        window.show();
        pump_until(HOST_TIMEOUT, || !sizes.borrow().is_empty());
        if sizes.borrow().is_empty() {
            println!("     (受け皿に実寸が付かない環境なので、大きさは確かめない)");
        } else {
            assert_eq!(host.size(), (120.0, 80.0), "指定した大きさになること");
            let element: FrameworkElement = panel.cast().expect("FrameworkElement");
            assert_eq!(
                (
                    element.ActualWidth().expect("幅"),
                    element.ActualHeight().expect("高さ")
                ),
                (120.0, 80.0),
                "置いた要素が受け皿いっぱいに広がること"
            );
            assert_eq!(
                sizes.borrow().last().copied(),
                Some(naui_core::HostSize::new(120.0, 80.0, host.scale_factor())),
                "大きさと倍率を伝える: {:?}",
                sizes.borrow()
            );
            assert_eq!(
                sizes.borrow().first().copied(),
                Some(naui_core::HostSize::new(120.0, 80.0, host.scale_factor())),
                "レイアウト前の 0 x 0 は伝えない"
            );
        }

        pump_until(HOST_TIMEOUT, || !attached.borrow().is_empty());
        if attached.borrow().is_empty() {
            println!("     (Loaded が届かない環境なので、窓への出入りは確かめない)");
            return Ok(());
        }
        assert_eq!(*attached.borrow(), vec![true], "窓に載ったら伝える");
        assert!(host.is_attached());
        window.set_child(&ui.label("空")?);
        pump_until(HOST_TIMEOUT, || attached.borrow().len() == 2);
        assert_eq!(
            *attached.borrow(),
            vec![true, false],
            "窓から外れたら伝える"
        );
        assert!(!host.is_attached());

        // 窓を閉じると XAML が中身を下ろすので、外れたと伝える (ほかの環境とは違う)。
        let closing = ui.window("NativeHost を閉じる", 240.0, 200.0)?;
        closing.set_child(&stack);
        closing.show();
        pump_until(HOST_TIMEOUT, || attached.borrow().len() == 3);
        closing.close();
        pump_until(HOST_TIMEOUT, || attached.borrow().len() == 4);
        assert_eq!(
            *attached.borrow(),
            vec![true, false, true, false],
            "窓を閉じたら外れたと伝える"
        );
        assert!(!host.is_attached());
        Ok(())
    }));
    window.close();
    match outcome {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

fn native_host_lets_go_of_elements(ui: &Ui) -> Result<()> {
    let host = ui.native_host()?;
    let children = native::<Grid>(&host).Children().expect("Children");
    let first: UIElement = TextBlock::new()
        .expect("TextBlock")
        .cast()
        .expect("UIElement");
    assert!(host.set_hosted_element(Some(&first)));

    // ほかの親を持つ要素は XAML が断るので、前のものを残して false を返す。
    let elsewhere = StackPanel::new().expect("StackPanel");
    let owned: UIElement = TextBlock::new()
        .expect("TextBlock")
        .cast()
        .expect("UIElement");
    elsewhere
        .Children()
        .expect("Children")
        .Append(&owned)
        .expect("追加");
    assert!(!host.set_hosted_element(Some(&owned)), "親のある要素は断る");
    assert_eq!(children.Size().expect("数"), 1);
    assert!(
        children.GetAt(0).expect("子") == first,
        "断ったときは前のものを残す"
    );
    assert!(host
        .hosted_element()
        .is_some_and(|element| element == first));

    let second = swap_chain_panel();
    assert!(host.set_hosted_element(Some(&second)));
    assert_eq!(children.Size().expect("数"), 1);
    assert!(children.GetAt(0).expect("子") == second);
    // 外した要素は親を持たないので、ほかへ入れられる。
    StackPanel::new()
        .expect("StackPanel")
        .Children()
        .expect("Children")
        .Append(&first)
        .expect("差し替えた前の要素は受け皿から外れていること");

    // 同じものを渡し直しても何も変わらない。
    assert!(host.set_hosted_element(Some(&second)));
    assert_eq!(children.Size().expect("数"), 1);

    assert!(host.set_hosted_element(None));
    assert_eq!(children.Size().expect("数"), 0, "空にすると外す");
    assert!(host.hosted_element().is_none());

    assert!(host.set_hosted_element(Some(&second)));
    drop(host);
    assert_eq!(children.Size().expect("数"), 0, "受け皿を落とすと外す");
    Ok(())
}

fn canvas_cursor_sets_the_protected_cursor(ui: &Ui) -> Result<()> {
    use naui_core::CursorShape;
    use naui_winui3::Microsoft::UI::Input::{InputSystemCursor, InputSystemCursorShape};

    let canvas = ui.canvas()?;
    let element = native::<UIElement>(&canvas);
    // `ProtectedCursor` は protected なメンバー。外から `IUIElementProtected` へ
    // QI して読み書きできることを、ここで確かめる。
    let shown = || -> Option<InputSystemCursorShape> {
        let cursor = element.ProtectedCursor().ok()?;
        Some(
            cursor
                .cast::<InputSystemCursor>()
                .expect("InputSystemCursor のはず")
                .CursorShape()
                .expect("形"),
        )
    };
    assert_eq!(canvas.cursor(), CursorShape::Arrow);
    assert_eq!(shown(), None, "最初は何も置かない");

    let expected = [
        (CursorShape::Text, InputSystemCursorShape::IBeam),
        (CursorShape::Crosshair, InputSystemCursorShape::Cross),
        (CursorShape::PointingHand, InputSystemCursorShape::Hand),
        (CursorShape::NotAllowed, InputSystemCursorShape::UniversalNo),
        (CursorShape::Grab, InputSystemCursorShape::SizeAll),
        (CursorShape::Grabbing, InputSystemCursorShape::SizeAll),
        (
            CursorShape::ResizeLeftRight,
            InputSystemCursorShape::SizeWestEast,
        ),
        (
            CursorShape::ResizeUpDown,
            InputSystemCursorShape::SizeNorthSouth,
        ),
        (
            CursorShape::ResizeTopLeftBottomRight,
            InputSystemCursorShape::SizeNorthwestSoutheast,
        ),
        (
            CursorShape::ResizeTopRightBottomLeft,
            InputSystemCursorShape::SizeNortheastSouthwest,
        ),
    ];
    for (shape, native) in expected {
        canvas.set_cursor(shape);
        assert_eq!(canvas.cursor(), shape);
        assert_eq!(shown(), Some(native), "{shape:?}");
    }

    canvas.set_cursor(CursorShape::Arrow);
    assert_eq!(canvas.cursor(), CursorShape::Arrow);
    assert_eq!(shown(), None, "Arrow は外して親の矢印に任せる");
    Ok(())
}

/// `PageView` puts each page into a `Page` its `Frame` goes to, under a row with a
/// back button (with an accessible name) and the title. The back button calls the
/// page's `on_back` and shows the page under it again; `PushedPage::pop` takes the
/// page and those over it off the back stack without calling it. A page taken off
/// gives its content back, so it can be pushed again.
fn pages_go_over_the_root_and_back(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{Button as XamlButton, Page, Panel};
    use naui_winui3::Microsoft::UI::Xaml::DependencyObject;

    let window = ui.window("ページ", 600.0, 400.0)?;
    let view = ui.page_view()?;
    let root = ui.label("根")?;
    view.set_root(&root);
    window.set_child(&view);
    window.show();
    let frame = view.native_frame();
    let current = || {
        frame
            .Content()
            .expect("Content")
            .cast::<Page>()
            .expect("Page")
    };
    let root_page = current();
    // 戻ると Frame は下のページを作り直すので、同じ Page かではなく、中身がどの
    // Page に入っているかで見る。
    fn under(element: &UIElement, target: &UIElement) -> bool {
        if element == target {
            return true;
        }
        if let Ok(border) = element.cast::<Border>() {
            return border.Child().is_ok_and(|child| under(&child, target));
        }
        let Ok(children) = element
            .cast::<naui_winui3::Microsoft::UI::Xaml::Controls::Panel>()
            .and_then(|panel| panel.Children())
        else {
            return false;
        };
        (0..children.Size().unwrap_or(0))
            .filter_map(|index| children.GetAt(index).ok())
            .any(|child| under(&child, target))
    }
    let holds = |page: &Page, widget: &dyn Widget| {
        page.Content()
            .is_ok_and(|content| under(&content, &widget.native_element()))
    };
    assert!(holds(&root_page, &root), "根の中身が出ること");
    assert!(
        !frame.CanGoBack().expect("CanGoBack"),
        "根からは戻れないこと"
    );

    let backs = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let counter = |name: &'static str| -> Box<dyn FnMut()> {
        let backs = backs.clone();
        Box::new(move || backs.borrow_mut().push(name))
    };
    let settings = ui.label("設定の中身")?;
    let first = view
        .push("設定", &settings, counter("設定"))
        .expect("積めること");
    let page = current();
    assert_ne!(page, root_page, "新しい Page へ移ること");
    assert_eq!(frame.BackStackDepth().expect("BackStackDepth"), 1);

    // ページの中身: 戻るボタンと見出しの行、その下に中身。
    let side = page
        .Content()
        .expect("Content")
        .cast::<Panel>()
        .expect("Panel");
    let header = side
        .Children()
        .and_then(|children| children.GetAt(0))
        .and_then(|element| element.cast::<Panel>())
        .expect("見出しの行");
    let parts = header.Children().expect("Children");
    let back = parts
        .GetAt(0)
        .and_then(|element| element.cast::<XamlButton>())
        .expect("戻るボタン");
    let title = parts
        .GetAt(1)
        .and_then(|element| element.cast::<TextBlock>())
        .expect("見出し");
    assert_eq!(title.Text().expect("Text").to_string(), "設定");
    assert_eq!(
        AutomationProperties::GetName(&back.cast::<DependencyObject>().expect("DependencyObject"))
            .expect("Name")
            .to_string(),
        naui_core::ui_strings().back,
        "戻るボタンは読み上げられる名前を持つこと"
    );

    automation::invoke(&back.cast::<UIElement>().expect("UIElement"));
    pump_until(Duration::from_millis(500), || backs.borrow().len() == 1);
    assert_eq!(
        *backs.borrow(),
        ["設定"],
        "戻るボタンで on_back が呼ばれること"
    );
    assert!(!first.is_shown());
    assert!(holds(&current(), &root), "根の中身が出るページへ戻ること");
    assert!(!frame.CanGoBack().expect("CanGoBack"));
    assert_eq!(
        frame
            .ForwardStack()
            .and_then(|stack| stack.Size())
            .expect("ForwardStack"),
        0,
        "進む先は残さないこと"
    );

    // 外したページの中身は放されるので、もう一度積める。
    let mut again = None;
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        again = view.push("設定", &settings, counter("もう一度"));
        again.is_some()
    });
    let again = again.expect("外したページの中身をもう一度積めること");

    let a = ui.label("一枚目")?;
    let b = ui.label("二枚目")?;
    let lower = view
        .push("一枚目", &a, counter("一枚目"))
        .expect("積めること");
    let upper = view
        .push("二枚目", &b, counter("二枚目"))
        .expect("積めること");
    assert_eq!(frame.BackStackDepth().expect("BackStackDepth"), 3);
    lower.pop();
    assert!(
        !lower.is_shown() && !upper.is_shown(),
        "上のページも一緒に外れること"
    );
    assert!(again.is_shown(), "下のページは残ること");
    assert_eq!(frame.BackStackDepth().expect("BackStackDepth"), 1);
    again.pop();
    assert!(holds(&current(), &root), "根の中身が出ること");
    assert_eq!(backs.borrow().len(), 1, "pop では on_back を呼ばないこと");

    // naui の `PageStack` は、戻った知らせを受けると `PushedPage` を捨てる。積んだ手を
    // 誰も持たなくなっても、ページが木から外れたら (`Unloaded`) 中身を放し、もう一度
    // 積めること。木に入ったページでないと `Unloaded` の道を通らないので、入るまで待つ。
    // 見出しは窓の幅に収まらないほど長くし、残りの幅で切られることも見る。
    let long_title = "窓の幅に収まらない長い見出し、".repeat(20);
    let note = ui.label("手を持たない中身")?;
    drop(
        view.push(&long_title, &note, counter("手を持たない"))
            .expect("積めること"),
    );
    let side = current()
        .Content()
        .and_then(|content| content.cast::<FrameworkElement>())
        .expect("ページの中身");
    pump_until(SCROLL_LAYOUT_TIMEOUT, || side.IsLoaded().unwrap_or(false));
    assert!(side.IsLoaded().expect("IsLoaded"), "ページが木に入ること");
    let parts = current()
        .Content()
        .and_then(|content| content.cast::<Panel>())
        .and_then(|side| side.Children())
        .and_then(|children| children.GetAt(0))
        .and_then(|header| header.cast::<Panel>())
        .and_then(|header| header.Children())
        .expect("見出しの行");
    let back = parts.GetAt(0).expect("戻るボタン");
    let title_width = parts
        .GetAt(1)
        .and_then(|title| title.cast::<FrameworkElement>())
        .and_then(|title| title.ActualWidth())
        .expect("見出しの幅");
    let side_width = side.ActualWidth().expect("ページの幅");
    assert!(
        title_width > 0.0 && title_width < side_width,
        "長い見出しはページの幅の中で切られること ({title_width} / {side_width})"
    );
    automation::invoke(&back);
    pump_until(Duration::from_millis(500), || backs.borrow().len() == 2);
    assert_eq!(
        backs.borrow().len(),
        2,
        "戻るボタンで on_back が呼ばれること"
    );
    let mut again = None;
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        again = view.push(&long_title, &note, counter("もう一度"));
        again.is_some()
    });
    let again = again.expect("手を持たずに外したページの中身も、もう一度積めること");
    again.pop();

    let held = ui.label("別の場所")?;
    let other = ui.stack(Orientation::Vertical)?;
    other.append(&held);
    assert!(
        view.push("断る", &held, counter("断る")).is_none(),
        "別のコンテナにある子は断ること"
    );
    window.close();
    Ok(())
}

/// Going back from a page, then pushing its content again before the page has left
/// the visual tree (`Unloaded`): the content is taken back from the leaving page and
/// shown on the new one, and the leaving page's `Unloaded` coming later does not take
/// it out of the new page.
///
/// With the system's animations on, the transition lasts a few hundred
/// milliseconds; opening the same page again in that time hits this. The test pushes
/// from the page's `on_back`, which comes before any message is pumped, so it is
/// before `Unloaded` with animations off too.
fn a_page_pushed_again_before_it_unloads(ui: &Ui) -> Result<()> {
    use naui_windows::PushedPage;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{Page, Panel};

    fn under(element: &UIElement, target: &UIElement) -> bool {
        if element == target {
            return true;
        }
        let Ok(children) = element.cast::<Panel>().and_then(|panel| panel.Children()) else {
            return false;
        };
        (0..children.Size().unwrap_or(0))
            .filter_map(|index| children.GetAt(index).ok())
            .any(|child| under(&child, target))
    }

    let window = ui.window("ページ", 600.0, 400.0)?;
    let view = ui.page_view()?;
    let root = ui.label("根")?;
    view.set_root(&root);
    window.set_child(&view);
    window.show();
    let frame = view.native_frame();
    let current = || {
        frame
            .Content()
            .expect("Content")
            .cast::<Page>()
            .expect("Page")
    };
    let content = ui.label("設定の中身")?;
    let target = content.native_element();

    // naui の `PageStack` と同じく、積んだ手はすぐ捨てる。戻る知らせの中で同じ中身を
    // 積み直し、その手と、そのとき古いページがもう木から外れていたかを残す。
    let unloaded = Arc::new(AtomicBool::new(false));
    let again: Rc<RefCell<Option<Option<PushedPage>>>> = Rc::new(RefCell::new(None));
    let unloaded_then = Rc::new(Cell::new(None::<bool>));
    let on_back: Box<dyn FnMut()> = {
        let view = view.clone();
        let content = content.clone();
        let unloaded = unloaded.clone();
        let again = again.clone();
        let unloaded_then = unloaded_then.clone();
        Box::new(move || {
            unloaded_then.set(Some(unloaded.load(Ordering::SeqCst)));
            *again.borrow_mut() = Some(view.push("設定", &content, Box::new(|| {})));
        })
    };
    drop(view.push("設定", &content, on_back).expect("積めること"));
    let side = current()
        .Content()
        .and_then(|content| content.cast::<FrameworkElement>())
        .expect("ページの中身");
    pump_until(SCROLL_LAYOUT_TIMEOUT, || side.IsLoaded().unwrap_or(false));
    assert!(side.IsLoaded().expect("IsLoaded"), "ページが木に入ること");
    {
        let unloaded = unloaded.clone();
        side.Unloaded(&RoutedEventHandler::new(move |_, _| {
            unloaded.store(true, Ordering::SeqCst);
            Ok(())
        }))
        .expect("Unloaded");
    }
    let back = side
        .cast::<Panel>()
        .and_then(|side| side.Children())
        .and_then(|children| children.GetAt(0))
        .and_then(|header| header.cast::<Panel>())
        .and_then(|header| header.Children())
        .and_then(|parts| parts.GetAt(0))
        .expect("戻るボタン");

    automation::invoke(&back);
    pump_until(Duration::from_millis(500), || again.borrow().is_some());
    assert_eq!(
        unloaded_then.get(),
        Some(false),
        "古いページが木から外れる前に積み直したこと"
    );
    let again = again
        .borrow_mut()
        .take()
        .flatten()
        .expect("木から外れる前のページの中身も、もう一度積めること");
    assert!(again.is_shown());
    let shown = current();
    assert_ne!(
        shown
            .Content()
            .and_then(|content| content.cast::<FrameworkElement>())
            .ok(),
        Some(side.clone()),
        "新しいページが出ること"
    );
    let holds = |page: &Page| page.Content().is_ok_and(|content| under(&content, &target));
    assert!(holds(&shown), "中身が新しいページに入ること");
    assert!(
        !under(&side.cast::<UIElement>().expect("UIElement"), &target),
        "古いページからは外れること"
    );

    // 古いページの `Unloaded` が後から届いても、新しいページの中身はそのまま。
    pump_until(SCROLL_LAYOUT_TIMEOUT, || unloaded.load(Ordering::SeqCst));
    assert!(
        unloaded.load(Ordering::SeqCst),
        "古いページが木から外れること"
    );
    pump_until(Duration::from_millis(100), || false);
    assert!(
        holds(&current()),
        "古いページの Unloaded で新しいページの中身が外れないこと"
    );

    // 新しいページを外せば、中身はまた積める。
    again.pop();
    let mut third = None;
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        third = view.push("設定", &content, Box::new(|| {}));
        third.is_some()
    });
    third.expect("外したページの中身をもう一度積めること").pop();
    window.close();
    Ok(())
}

/// In a right-to-left layout the back arrow above a page points right, as in
/// `NavigationView`'s back button: it is the `E72B` glyph in a `FontIcon` with
/// `MirroredWhenRightToLeft`. XAML does not mirror text, so a glyph (or a
/// `SymbolIcon`) under a right-to-left `FlowDirection` alone keeps pointing left.
fn page_back_arrow_turns_in_a_right_to_left_layout(ui: &Ui) -> Result<()> {
    use naui_winui3::Microsoft::UI::Xaml::Controls::{Button as XamlButton, FontIcon, Page, Panel};
    use naui_winui3::Microsoft::UI::Xaml::FlowDirection;

    naui_core::set_app_layout_direction(Some(LayoutDirection::Rtl));
    let built = (|| -> Result<_> {
        let window = ui.window("戻る矢印", 400.0, 300.0)?;
        let view = ui.page_view()?;
        view.set_root(&ui.label("根")?);
        window.set_child(&view);
        Ok((window, view))
    })();
    naui_core::set_app_layout_direction(None);
    let (window, view) = built?;
    window.show();
    let content = ui.label("中身")?;
    let _page = view
        .push("設定", &content, Box::new(|| {}))
        .expect("積めること");

    let icon = view
        .native_frame()
        .Content()
        .and_then(|page| page.cast::<Page>())
        .and_then(|page| page.Content())
        .and_then(|side| side.cast::<Panel>())
        .and_then(|side| side.Children())
        .and_then(|children| children.GetAt(0))
        .and_then(|header| header.cast::<Panel>())
        .and_then(|header| header.Children())
        .and_then(|parts| parts.GetAt(0))
        .and_then(|back| back.cast::<XamlButton>())
        .and_then(|back| back.Content())
        .expect("戻るボタンの中身");
    let icon = icon
        .cast::<FontIcon>()
        .unwrap_or_else(|_| panic!("矢印は FontIcon であること"));
    assert_eq!(icon.Glyph().expect("Glyph").to_string(), "\u{E72B}");
    assert!(
        icon.MirroredWhenRightToLeft()
            .expect("MirroredWhenRightToLeft"),
        "右から左では矢印を裏返すこと"
    );
    // 向きは木に入ってから継ぐ。Frame が Page を載せ終わるまで待つ。
    let element = icon.cast::<FrameworkElement>().expect("FrameworkElement");
    let direction = || element.FlowDirection().expect("FlowDirection");
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        direction() == FlowDirection::RightToLeft
    });
    assert_eq!(
        direction(),
        FlowDirection::RightToLeft,
        "矢印は窓の向きを継ぐこと"
    );
    window.close();
    Ok(())
}

/// In a right-to-left layout the chevron of a collapsed branch points left, along the
/// reading direction, in both surfaces of `Tree`: the `TreeView` of single selection
/// (its rows' `CollapsedGlyph` is `\u{E76B}`) and the `ListView` of multiple selection
/// (the chevron is a `FontIcon` with `MirroredWhenRightToLeft`). By itself WinUI's
/// `TreeView` keeps pointing right there. The chevron of an expanded branch points
/// down, and a left-to-right layout keeps both as they were.
fn tree_chevrons_point_along_a_right_to_left_layout(ui: &Ui) -> Result<()> {
    use naui_core::{SelectionMode, TreeItem};
    use naui_winui3::Microsoft::UI::Xaml::Controls::FontIcon;
    use naui_winui3::Microsoft::UI::Xaml::Media::VisualTreeHelper;
    use naui_winui3::Microsoft::UI::Xaml::{DependencyObject, FlowDirection};

    /// The texts of the shown `TextBlock`s named `name` under `object`: the chevrons
    /// in `TreeViewItem`'s template (`CollapsedGlyph` / `ExpandedGlyph`).
    fn template_glyphs(object: &DependencyObject, name: &str, out: &mut Vec<String>) {
        if let Ok(text) = object.cast::<TextBlock>() {
            if text.Name().is_ok_and(|n| n == name) && text.Visibility() == Ok(Visibility::Visible)
            {
                out.push(text.Text().unwrap_or_default().to_string());
            }
        }
        let count = VisualTreeHelper::GetChildrenCount(object).unwrap_or(0);
        for index in 0..count {
            if let Ok(child) = VisualTreeHelper::GetChild(object, index) {
                template_glyphs(&child, name, out);
            }
        }
    }

    for direction in [LayoutDirection::Ltr, LayoutDirection::Rtl] {
        let rtl = direction.is_rtl();
        naui_core::set_app_layout_direction(Some(direction));
        let built = (|| -> Result<_> {
            let window = ui.window("ツリーの山形の向き", 480.0, 320.0)?;
            let row = ui.stack(Orientation::Horizontal)?;
            let mut trees = Vec::new();
            for mode in [SelectionMode::Single, SelectionMode::Multiple] {
                let tree = ui.tree()?;
                tree.set_selection_mode(mode);
                // 0 src (開く), 1 main.rs, 2 docs (閉じたまま)。
                tree.set_items(&[
                    TreeItem::new("src").child(TreeItem::new("main.rs")),
                    TreeItem::new("docs").child(TreeItem::new("guide.md")),
                ]);
                tree.set_expanded(&[0], true);
                tree.set_sizing(Sizing::fill());
                row.append(&tree);
                trees.push(tree);
            }
            window.set_child(&row);
            Ok((window, row, trees))
        })();
        naui_core::set_app_layout_direction(None);
        let (window, _row, trees) = built?;
        let label = if rtl { "右から左" } else { "左から右" };

        // 複数選択: 山形は反転の印の付いた FontIcon。字は向きによらず同じ。
        let list = trees[1].native_list_view().expect("複数選択の ListView");
        let items = list.Items().expect("Items");
        let chevron = |index: u32| {
            items
                .GetAt(index)
                .and_then(|item| item.cast::<ListViewItem>())
                .and_then(|item| item.Content())
                .and_then(|content| content.cast::<Grid>())
                .and_then(|line| line.Children())
                .and_then(|children| children.GetAt(0))
                .and_then(|child| child.cast::<XamlButton>())
                .and_then(|button| button.Content())
                .and_then(|content| content.cast::<FontIcon>())
                .expect("複数選択の山形は FontIcon")
        };
        let (open, closed) = (chevron(0), chevron(2));
        for (icon, glyph, what) in [
            (&open, "\u{E70D}", "開いた枝"),
            (&closed, "\u{E76C}", "閉じた枝"),
        ] {
            assert_eq!(
                icon.Glyph().expect("Glyph").to_string(),
                glyph,
                "{label}: 複数選択の{what}"
            );
            assert!(
                icon.MirroredWhenRightToLeft()
                    .expect("MirroredWhenRightToLeft"),
                "{label}: 複数選択の{what}は右から左で裏返す"
            );
        }

        // 裏返るのは向きを継いでから。窓を出して、山形が窓の向きを継ぐまで待つ。
        let expected = if rtl {
            FlowDirection::RightToLeft
        } else {
            FlowDirection::LeftToRight
        };
        let flow = || closed.FlowDirection().expect("FlowDirection");
        window.show();
        pump_until(SCROLL_LAYOUT_TIMEOUT, || flow() == expected);
        assert_eq!(flow(), expected, "{label}: 複数選択の山形は窓の向きを継ぐ");

        // 単一選択: TreeViewItem のテンプレートの山形。閉じた枝は右から左でだけ
        // 左向きの字 (E76B) になり、開いた枝は下向き (E70D) のまま。
        let root = trees[0]
            .native_tree_view()
            .cast::<DependencyObject>()
            .expect("DependencyObject");
        let shown = |name: &str| {
            let mut out = Vec::new();
            template_glyphs(&root, name, &mut out);
            out
        };
        pump_until(SCROLL_LAYOUT_TIMEOUT, || {
            !shown("CollapsedGlyph").is_empty() && !shown("ExpandedGlyph").is_empty()
        });
        let (collapsed, expanded) = (shown("CollapsedGlyph"), shown("ExpandedGlyph"));
        if collapsed.is_empty() || expanded.is_empty() {
            println!(
                "     (TreeView の行が画面に載らない環境なので、{label}の単一選択の山形は確かめずに通す)"
            );
        } else {
            let want = if rtl { "\u{E76B}" } else { "\u{E76C}" };
            assert!(
                collapsed.iter().all(|glyph| glyph == want),
                "{label}: 単一選択の閉じた枝の山形 {collapsed:?}"
            );
            assert_eq!(expanded, ["\u{E70D}"], "{label}: 単一選択の開いた枝の山形");
        }
        window.close();
    }
    Ok(())
}

/// Showing another window takes the activity from the first one, and closing it gives
/// it back. In sessions where the test
/// cannot come to the front, it passes without checking.
fn window_activity_moves_between_windows(ui: &Ui) -> Result<()> {
    let first = ui.window("一つめ", 320.0, 200.0)?;
    first.set_child(&ui.label("中身")?);
    let seen = Rc::new(RefCell::new(Vec::new()));
    first.on_active_change({
        let seen = seen.clone();
        move |active| seen.borrow_mut().push(active)
    });
    assert!(!first.is_active(), "表示する前");
    first.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || !seen.borrow().is_empty());
    if !first.is_active() {
        println!("     (前面に出られない環境なので、確かめずに通す)");
        first.close();
        return Ok(());
    }
    pump_until(Duration::from_millis(200), || false);
    assert_eq!(*seen.borrow(), [true]);

    let second = ui.window("二つめ", 320.0, 200.0)?;
    second.set_child(&ui.label("中身")?);
    second.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || {
        seen.borrow().len() == 2 && second.is_active()
    });
    assert!(second.is_active() && !first.is_active());
    assert_eq!(*seen.borrow(), [true, false]);
    second.close();
    first.show();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || seen.borrow().len() == 3);
    assert_eq!(*seen.borrow(), [true, false, true]);
    first.close();
    pump_until(SCROLL_LAYOUT_TIMEOUT, || seen.borrow().len() == 4);
    assert_eq!(seen.borrow().last(), Some(&false), "閉じると非アクティブ");
    Ok(())
}
