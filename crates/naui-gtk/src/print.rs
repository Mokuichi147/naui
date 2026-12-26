//! Printing (`GtkPrintOperation`).
//!
//! GTK asks how many pages there are once the user has chosen the paper
//! (`begin-print`), then for each page (`draw-page`) with a cairo context for the
//! printer. naui lays the [`PrintJob`] out in the first and replays the commands of
//! its pages in the second, with the same code a `Canvas` draws with, so the output
//! holds lines and text, not pixels. The dialog's own preview goes the same way.
//!
//! The whole paper is drawn on (`use-full-page`) in points; the margins are naui's,
//! widened where the printer cannot reach.
//!
//! The dialog is GTK's own or, where there is a print portal, the portal's (GTK 4.18 and
//! later take it outside a sandbox too). The portal tells GTK only that the pages were
//! taken: a preview from its dialog, and a file it could not write, look like a print.
//!
//! Color roles are the painter's own light ones: GTK only tells the colors of the
//! theme on the screen, which may be a dark one.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use gtk::pango;
use gtk::prelude::*;
use naui_core::{
    Error, PageOrientation, Painter, Paper, PaperEdges, PaperSize, PrintJob, PrintOutcome,
    PrintedPages, Result,
};

use crate::canvas;

/// A print operation for `job`, drawing text in `font`. It is not run yet.
fn operation(job: &PrintJob, font: Option<pango::FontDescription>) -> gtk::PrintOperation {
    let operation = gtk::PrintOperation::new();
    operation.set_job_name(job.title());
    if let Some(name) = file_name(job.title()) {
        let settings = gtk::PrintSettings::new();
        settings.set(gtk::PRINT_SETTINGS_OUTPUT_BASENAME, Some(&name));
        operation.set_print_settings(Some(&settings));
    }
    operation.set_unit(gtk::Unit::Points);
    operation.set_use_full_page(true);
    // 用紙と向きを印刷ダイアログの中で選べるようにする。
    operation.set_embed_page_setup(true);
    operation.set_default_page_setup(Some(&page_setup(job)));

    // プレビューは印刷と別に `begin-print` を呼ぶので、並べた結果はそのつど入れ替わる。
    let pages: Rc<RefCell<Option<PrintedPages>>> = Rc::default();
    operation.connect_begin_print({
        let job = job.clone();
        let font = font.clone();
        let pages = pages.clone();
        move |operation, context| {
            let measured = text_context(context, font.as_ref());
            let laid_out = job.lay_out(&paper_of(context), move |width, height| {
                Painter::with_text_measure(width, height, move |text, size| {
                    canvas::text_width(&canvas::text_layout(&measured, text, size))
                })
            });
            operation.set_n_pages(i32::try_from(laid_out.pages().len()).unwrap_or(i32::MAX));
            *pages.borrow_mut() = Some(laid_out);
        }
    });
    operation.connect_draw_page(move |_, context, number| {
        let pages = pages.borrow();
        let commands = usize::try_from(number)
            .ok()
            .and_then(|number| pages.as_ref()?.pages().get(number));
        if let Some(commands) = commands {
            let text = text_context(context, font.as_ref());
            canvas::replay(&text, &context.cairo_context(), commands);
        }
    });
    operation
}

/// The file name to offer for a job named `title` when it is saved, without the
/// extension, which GTK adds. `None` leaves it to GTK.
fn file_name(title: &str) -> Option<String> {
    // `/` があると、無いフォルダーの中を指してしまう。
    let name: String = title
        .chars()
        .map(|c| if c == '/' || c.is_control() { '-' } else { c })
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Balances a reference GTK 4.20 and later drop once too often after a preview from
/// its own dialog, which aborts the process (cairo asserts the count). Call it once
/// per preview, when `context` has its cairo context.
fn keep_preview_surface(context: &gtk::PrintContext) {
    // `preview_print_idle_done` が、`launch_preview` で手放した面をもう一度手放す
    // (GTK の 67bba902 から)。GTK が直した後は、書き終えた面が 1 つ残るだけになる。
    if (gtk::major_version(), gtk::minor_version()) >= (4, 20) {
        std::mem::forget(context.cairo_context().target());
    }
}

/// The Pango context to lay text out for `context`, in the font of the window.
///
/// Sizes in it are in points, since that is the unit of the operation.
fn text_context(
    context: &gtk::PrintContext,
    font: Option<&pango::FontDescription>,
) -> pango::Context {
    let text = context.create_pango_context();
    if let Some(font) = font {
        text.set_font_description(Some(font));
    }
    text
}

/// The paper and orientation the dialog starts with.
fn page_setup(job: &PrintJob) -> gtk::PageSetup {
    // 何も選ばなければ、GTK がロケールから決める用紙になる。
    let setup = gtk::PageSetup::new();
    if let Some(paper) = job.paper() {
        setup.set_paper_size_and_default_margins(&gtk::PaperSize::new(Some(paper_name(paper))));
    }
    setup.set_orientation(match job.orientation() {
        PageOrientation::Portrait => gtk::PageOrientation::Portrait,
        PageOrientation::Landscape => gtk::PageOrientation::Landscape,
    });
    setup
}

/// The PWG 5101.1 name GTK knows a paper by.
fn paper_name(paper: PaperSize) -> &'static str {
    match paper {
        PaperSize::A3 => "iso_a3",
        PaperSize::A5 => "iso_a5",
        PaperSize::Letter => "na_letter",
        PaperSize::Legal => "na_legal",
        PaperSize::Tabloid => "na_ledger",
        _ => "iso_a4",
    }
}

/// The paper chosen in the dialog, the way it is turned.
fn paper_of(context: &gtk::PrintContext) -> Paper {
    // 紙全体に描く設定なので、幅と高さは向きも込みの紙の大きさ。
    let mut paper = Paper::with_size(context.width(), context.height());
    if let Some((top, bottom, left, right)) = context.hard_margins() {
        let upright = PaperEdges {
            top,
            right,
            bottom,
            left,
        };
        paper.unprintable = turned(upright, context.page_setup().orientation());
    }
    paper
}

/// The edges of the paper as the page sees them. The printer gives them for the paper
/// upright, and GTK does not turn them.
fn turned(upright: PaperEdges, orientation: gtk::PageOrientation) -> PaperEdges {
    let PaperEdges {
        top,
        right,
        bottom,
        left,
    } = upright;
    match orientation {
        gtk::PageOrientation::Landscape => PaperEdges {
            top: left,
            right: top,
            bottom: right,
            left: bottom,
        },
        gtk::PageOrientation::ReversePortrait => PaperEdges {
            top: bottom,
            right: left,
            bottom: top,
            left: right,
        },
        gtk::PageOrientation::ReverseLandscape => PaperEdges {
            top: right,
            right: bottom,
            bottom: left,
            left: top,
        },
        _ => upright,
    }
}

fn to_error(error: &gtk::glib::Error) -> Error {
    Error::new("print", error.to_string())
}

/// Shows the print dialog for `job` on `window`.
pub(crate) fn print(window: &gtk::Window, job: &PrintJob) -> Result<()> {
    let font = window.pango_context().font_description();
    let operation = operation(job, font);
    // ダイアログの間もメインループを回し続ける。
    operation.set_allow_async(true);
    operation.set_show_progress(true);

    // GTK 自身のダイアログからのプレビューも、印刷したときと同じ `Apply` で終わる。
    // ポータルのダイアログからのものは、ここには伝わらない。
    let previewed = Rc::new(Cell::new(false));
    operation.connect_preview({
        let previewed = previewed.clone();
        move |_, _, _, _| {
            previewed.set(true);
            // 表示は GTK に任せる。
            false
        }
    });
    operation.connect_begin_print({
        let previewed = previewed.clone();
        move |_, context| {
            if previewed.get() {
                keep_preview_surface(context);
            }
        }
    });

    // `run` の中で終わることもある (ダイアログを出せないなど)。エラーを `Err` と
    // `on_finish` の両方で伝えないよう、戻るまでは控えておく。
    let running = Rc::new(Cell::new(true));
    let early: Rc<RefCell<Option<PrintOutcome>>> = Rc::default();
    operation.connect_done({
        let job = job.clone();
        let running = running.clone();
        let early = early.clone();
        move |operation, result| {
            let outcome = match result {
                // プレビューの窓からも印刷できるが、したかどうかは分からない。
                gtk::PrintOperationResult::Apply if previewed.get() => PrintOutcome::Unknown,
                gtk::PrintOperationResult::Apply => PrintOutcome::Sent,
                gtk::PrintOperationResult::Error => {
                    PrintOutcome::Failed(operation.error().map_or_else(
                        || Error::new("print", "the print failed"),
                        |error| to_error(&error),
                    ))
                }
                _ => PrintOutcome::Canceled,
            };
            if running.get() {
                *early.borrow_mut() = Some(outcome);
            } else {
                job.finish(outcome);
            }
        }
    });
    let result = operation.run(gtk::PrintOperationAction::PrintDialog, Some(window));
    running.set(false);
    if let Err(error) = result {
        return Err(to_error(&error));
    }
    let outcome = early.borrow_mut().take();
    if let Some(outcome) = outcome {
        job.finish(outcome);
    }
    Ok(())
}

/// Prints `job` into a PDF file at `path` through the same print operation, without
/// any dialog and without a printer. **For automated tests only.**
#[doc(hidden)]
pub fn print_to_pdf_for_test(job: &PrintJob, path: &Path) -> Result<()> {
    let operation = operation(job, None);
    operation.set_export_filename(path);
    operation
        .run(gtk::PrintOperationAction::Export, gtk::Window::NONE)
        .map(|_| ())
        .map_err(|error| to_error(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_become_file_names() {
        assert_eq!(file_name("月次 report").as_deref(), Some("月次 report"));
        assert_eq!(file_name("2026/12\n").as_deref(), Some("2026-12-"));
        assert_eq!(file_name("  "), None);
    }

    #[test]
    fn edges_turn_with_the_paper() {
        let upright = PaperEdges {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.0,
        };
        let turned = |orientation| {
            let edges = turned(upright, orientation);
            [edges.top, edges.right, edges.bottom, edges.left]
        };
        use gtk::PageOrientation as O;
        assert_eq!(turned(O::Portrait), [1.0, 2.0, 3.0, 4.0]);
        // 横向きのページの左は紙の下、上は紙の左 (GTK のページの回し方)。
        assert_eq!(turned(O::Landscape), [4.0, 1.0, 2.0, 3.0]);
        assert_eq!(turned(O::ReversePortrait), [3.0, 4.0, 1.0, 2.0]);
        assert_eq!(turned(O::ReverseLandscape), [2.0, 3.0, 4.0, 1.0]);
    }
}
