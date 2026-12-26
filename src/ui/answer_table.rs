//! Tables in answers and reports: wide ones scroll sideways, and each can be copied to a spreadsheet.

use std::time::Duration;

use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::component::text::{TableData, TextView, TextViewStyle};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClipboardItem, Overflow, Rgba, ScrollHandle, StyleRefinement, Window, div, px, svg};

use super::a11y::a11y_button;
use super::palette::OledPalette;

/// Columns keep their words whole; a table that no longer fits scrolls instead of squeezing.
pub fn style() -> TextViewStyle {
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(Overflow::Scroll);
    table.background = super::palette::table_wash();
    TextViewStyle { table, ..Default::default() }
}

/// `ink`: a view with its own style no longer takes the text color around it.
pub fn with_tables(view: TextView, ink: Rgba, p: &OledPalette) -> TextView {
    let p = *p;
    // Styled headings come with a whole text style, tables included.
    let view = if super::palette::headings_styled() { view } else { view.style(style()) };
    view.text_color(ink).table_actions(move |table, window, cx| below(table, &p, window, cx))
}

/// The table as spreadsheets paste it: tabs between cells, quotes where a cell has a tab, line or quote.
fn for_spreadsheet(table: &TableData) -> String {
    let cell = |c: &String| {
        if c.contains(['\t', '\n', '\r', '"']) { format!("\"{}\"", c.replace('"', "\"\"")) } else { c.clone() }
    };
    std::iter::once(&table.headers)
        .chain(&table.rows)
        .map(|row| row.iter().map(cell).collect::<Vec<_>>().join("\t"))
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// The strip under a table: its sideways scrollbar and the copy button.
fn below(table: &TableData, p: &OledPalette, window: &mut Window, cx: &mut App) -> AnyElement {
    let at = table.span.as_ref().map_or(0, |s| s.start);
    // The same key the text view keeps this table's scroll position under.
    let scroll = window.use_keyed_state(("table-scroll", at), cx, |_, _| ScrollHandle::default()).read(cx).clone();
    let copied = window.use_keyed_state(("table-copied", at), cx, |_, _| 0usize);
    let done = *copied.read(cx) > 0;
    let ink = if done { p.signal } else { p.ink_3 };
    let (hover, text) = (p.hover, for_spreadsheet(table));
    div()
        .w_full()
        .child(
            div().relative().w_full().h(px(8.)).child(
                Scrollbar::horizontal(&scroll).id(("table-bar", at)).mode(ScrollbarMode::Always).viewport_from_layout(),
            ),
        )
        .child(
            // Nothing to scroll: the button takes the scrollbar's place, close to the table.
            div().flex().justify_end().when(scroll.max_offset().x <= px(0.), |d| d.mt(px(-8.))).child(
                a11y_button(div().id("copy-table"), p.signal, if done { "Table copied" } else { "Copy table" }, true)
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(crate::ui::palette::corner(5.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .active(|s| crate::ui::theme::press(s, 0.76))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        copied.update(cx, |n, cx| {
                            *n += 1;
                            cx.notify();
                        });
                        let copied = copied.downgrade();
                        cx.spawn(async move |cx| {
                            cx.background_executor().timer(Duration::from_millis(1500)).await;
                            let _ = copied.update(cx, |n, cx| {
                                *n = n.saturating_sub(1);
                                cx.notify();
                            });
                        })
                        .detach();
                    })
                    .child(svg().path(if done { "icons/check.svg" } else { "icons/copy.svg" }).size(px(11.5)).text_color(ink))
                    .child(div().text_size(crate::ui::theme::ts(11.)).text_color(ink).child(if done { "Copied" } else { "Copy table" })),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_table_pastes_into_cells() {
        let table = TableData {
            headers: vec!["Name".into(), "Price".into()],
            rows: vec![vec!["a \"b\"".into(), "1,250".into()], vec!["two\nlines".into()]],
            ..Default::default()
        };
        assert_eq!(for_spreadsheet(&table), "Name\tPrice\r\n\"a \"\"b\"\"\"\t1,250\r\n\"two\nlines\"");
    }
}
