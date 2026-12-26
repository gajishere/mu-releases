//! "Free up space" in Settings: shows what old runs left behind and removes it.

use super::*;
use crate::cleanup::{self, Leftovers, size_label};

#[derive(Default)]
pub(super) enum Cleanup {
    #[default]
    Idle,
    Busy(&'static str),
    Found {
        left: Leftovers,
        /// Freed since the page was opened.
        freed: u64,
        /// The button for unsaved work was pressed once.
        sure: bool,
    },
}

impl Cleanup {
    fn text(&self) -> String {
        let folders = |n: usize| if n == 1 { "1 folder".to_string() } else { format!("{n} folders") };
        match self {
            Cleanup::Idle => "Removes folders that finished workers and mu's browser left on this PC.".into(),
            Cleanup::Busy(what) => format!("{what}\u{2026}"),
            Cleanup::Found { left, freed, sure } => {
                let mut s = match (*freed, left.safe.folders.len()) {
                    (0, 0) => "Nothing to clean up.".to_string(),
                    (f, 0) => format!("{} freed.", size_label(f)),
                    (_, n) => format!("{} can go, up to {}.", folders(n), size_label(left.safe.bytes)),
                };
                if !left.unsaved.folders.is_empty() {
                    let (n, size) = (folders(left.unsaved.folders.len()), size_label(left.unsaved.bytes));
                    s.push_str(&if *sure {
                        format!(" Delete {n} with work that is nowhere else? This can't be undone.")
                    } else {
                        format!(" {n} ({size}) with work that was never added to a project will stay.")
                    });
                }
                s
            }
        }
    }
}

impl MuApp {
    fn folders_in_use(&self) -> HashSet<PathBuf> {
        self.sessions
            .iter()
            .flat_map(|s| {
                let workers = s.active_workers.iter().filter_map(|w| w.folder.clone());
                let stopped = s.unfinished_workers.iter().filter_map(|w| w.folder.clone());
                workers.chain(stopped).chain([s.working_dir.clone()])
            })
            .filter(|f| !f.is_empty())
            .map(PathBuf::from)
            .collect()
    }

    /// Removes `pile` first when there is one, then looks again.
    fn clean_up(&mut self, pile: Option<(cleanup::Pile, bool)>, freed: u64, cx: &mut Context<Self>) {
        if matches!(self.cleanup, Cleanup::Busy(_)) {
            return;
        }
        self.cleanup = Cleanup::Busy(if pile.is_some() { "Cleaning up" } else { "Looking" });
        let (rt, in_use) = (self.runtime.clone(), self.folders_in_use());
        cx.spawn(async move |weak, cx| {
            let done = rt
                .spawn_blocking(move || {
                    let gone = pile.map_or(0, |(mut p, recheck)| {
                        p.folders.retain(|f| !in_use.iter().any(|u| u.starts_with(f)));
                        cleanup::remove(&p, recheck)
                    });
                    (cleanup::find(&in_use), freed + gone)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.cleanup = match done {
                    Ok((left, freed)) => Cleanup::Found { left, freed, sure: false },
                    Err(_) => Cleanup::Idle,
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_cleanup_row(&self, sr: &SettingRow, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();
        let interactive = crate::ui::a11y::settings_controls_interactive(self.settings_open);
        let button = |id: &'static str, variant, label: &'static str| {
            crate::ui::a11y::a11y_button(
                crate::ui::primitives::action_button(id, &p, variant, label, px(12.), crate::ui::palette::corner(6.)),
                p.signal,
                label,
                interactive,
            )
        };
        use crate::ui::primitives::ButtonVariant::{Danger, Secondary};
        let look = || button("cleanup-look", Secondary, "Look for leftovers").on_click(cx.listener(|this, _, _, cx| this.clean_up(None, 0, cx)));
        let mut buttons: Vec<AnyElement> = vec![];
        match &self.cleanup {
            Cleanup::Idle => buttons.push(look().into_any_element()),
            Cleanup::Busy(_) => {}
            Cleanup::Found { left, sure, .. } => {
                if !left.safe.folders.is_empty() {
                    buttons.push(
                        button("cleanup-go", Secondary, "Clean up")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Cleanup::Found { left, freed, .. } = &this.cleanup {
                                    let (pile, freed) = (left.safe.clone(), *freed);
                                    this.clean_up(Some((pile, true)), freed, cx);
                                }
                            }))
                            .into_any_element(),
                    );
                }
                if !left.unsaved.folders.is_empty() {
                    let (variant, label) = if *sure { (Danger, "Delete for good") } else { (Danger, "Delete unsaved work\u{2026}") };
                    if let Some(first) = left.unsaved.folders.first().cloned().filter(|_| !*sure) {
                        buttons.push(
                            button("cleanup-show", Secondary, "Show folders").on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&first))).into_any_element(),
                        );
                    }
                    if *sure {
                        buttons.push(
                            button("cleanup-keep", Secondary, "Keep")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Cleanup::Found { sure, .. } = &mut this.cleanup {
                                        *sure = false;
                                    }
                                    cx.notify();
                                }))
                                .into_any_element(),
                        );
                    }
                    buttons.push(
                        button(if *sure { "cleanup-delete" } else { "cleanup-unsaved" }, variant, label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let Cleanup::Found { left, freed, sure } = &mut this.cleanup else { return };
                                if !*sure {
                                    *sure = true;
                                    cx.notify();
                                    return;
                                }
                                let (pile, freed) = (left.unsaved.clone(), *freed);
                                this.clean_up(Some((pile, false)), freed, cx);
                            }))
                            .into_any_element(),
                    );
                }
                if buttons.is_empty() {
                    buttons.push(look().into_any_element());
                }
            }
        }
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().text_size(crate::ui::theme::ts(13.)).text_color(p.ink_1).child(sr.title_el(&p)))
                    .child(div().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_3).child(self.cleanup.text()))
                    .children(sr.hint_el(&p)),
            )
            .when(!buttons.is_empty(), |d| d.child(div().flex().gap_2().children(buttons)))
            .into_any_element()
    }
}
