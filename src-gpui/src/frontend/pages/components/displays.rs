//! The displays whose taskbars the taskbar monitor sits on, on the
//! components page: the primary display's, those checked in a list, or
//! every display's (`TaskbarMonitor::spread`).
use super::*;
use crate::frontend::monitors::MonitorPatch;
use crate::settings::TaskbarMonitorPatch;

/// Every display, among the panel's choices by key: no display's key.
pub(in crate::frontend) const EVERYWHERE: &str = "*";
/// A display to check.
const ROW: f32 = 32.;

/// A text of the choice's (`components.taskbar.display.*`).
fn wording(key: &str) -> String {
    label(&format!("components.taskbar.display.{key}"))
}

/// A display to check: its key, its name with its size, and whether it is
/// the primary one.
struct Offered {
    key: String,
    name: String,
    primary: bool,
}

/// Each display by its monitor's name, alike names numbered, with its size
/// when `sized`; then those `chosen` and away now, so that they show.
fn offered(chosen: &[&str], sized: bool) -> Vec<Offered> {
    let displays = crate::shell::displays::displays();
    let names = displays
        .iter()
        .enumerate()
        .map(|(index, display)| {
            if display.name.is_empty() {
                tr!("components.taskbar.display.unnamed", index = index + 1)
            } else {
                display.name.clone()
            }
        })
        .collect::<Vec<_>>();
    let mut offered = Vec::new();
    for (index, display) in displays.iter().enumerate() {
        let alike = names.iter().filter(|name| **name == names[index]).count();
        let name = if alike > 1 {
            let nth = names[..index]
                .iter()
                .filter(|name| **name == names[index])
                .count();
            format!("{} {}", names[index], nth + 1)
        } else {
            names[index].clone()
        };
        let name = if sized {
            tr!(
                "components.taskbar.display.item",
                name = name,
                width = display.width(),
                height = display.height()
            )
        } else {
            name
        };
        offered.push(Offered {
            key: display.key.clone(),
            name,
            primary: display.primary,
        });
    }
    for key in chosen {
        if !displays.iter().any(|display| display.key == *key) {
            offered.push(Offered {
                key: (*key).to_owned(),
                name: wording("absent"),
                primary: false,
            });
        }
    }
    offered
}

/// The displays the taskbar monitor can sit on, as its panel offers them:
/// the primary display (an empty key), whichever that is, then each display
/// (`offered`).
pub(in crate::frontend) fn display_choices(chosen: &[&str]) -> Vec<(String, String)> {
    std::iter::once((String::new(), wording("primary")))
        .chain(
            offered(chosen, false)
                .into_iter()
                .map(|display| (display.key, display.name)),
        )
        .collect()
}

/// `chosen` with the display `key` checked or unchecked.
fn toggled(chosen: &[String], key: &str) -> Vec<String> {
    let mut next = chosen.to_vec();
    match next.iter().position(|of| of == key) {
        Some(index) => {
            next.remove(index);
        }
        None => next.push(key.to_owned()),
    }
    next
}

impl Desktop {
    /// The display card: the primary display, chosen ones or all of them,
    /// and under it the list to choose from.
    pub(super) fn taskbar_display_card(&self, cx: &mut Context<Self>) -> SectionCard {
        let p = self.nav.palette;
        let monitor = &self.held.settings.taskbar_monitor;
        let chosen = monitor
            .chosen_displays()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let every = monitor.every_display;
        let some = !every && !chosen.is_empty();
        // Going over to chosen ones, those chosen before come back, or the
        // primary display is the first.
        let some_patch = TaskbarMonitorPatch::displays(if chosen.is_empty() {
            crate::shell::displays::displays()
                .into_iter()
                .take(1)
                .map(|display| display.key)
                .collect()
        } else {
            chosen.clone()
        });
        let choice = |name: &str, patch: TaskbarMonitorPatch, on: bool| {
            (
                wording(name),
                None,
                FrontendAction::Invoke(crate::app_command::UiCommand::SetTaskbarMonitor(patch)),
                on,
            )
        };
        let mode = self.segments(
            "setting-taskbarDisplay",
            vec![
                choice(
                    "primary",
                    TaskbarMonitorPatch::displays(Vec::new()),
                    !every && !some,
                ),
                choice("chosen", some_patch, some),
                choice("all", TaskbarMonitorPatch::everywhere(), every),
            ],
            cx,
        );
        let title = wording("title");
        let desc = wording(if every { "note" } else { "desc" });
        let body = some.then(|| {
            let keys = chosen.iter().map(String::as_str).collect::<Vec<_>>();
            let rows = offered(&keys, true)
                .into_iter()
                .enumerate()
                .map(|(index, display)| self.display_row(index, display, &chosen, cx))
                .collect::<Vec<_>>();
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(rows)
                .child(
                    div()
                        .mt(px(6.))
                        .text_size(theme::font(12.))
                        .text_color(p.muted)
                        .child(wording("note")),
                )
                .into_any_element()
        });
        let element = self.setting_card(
            "taskbarDisplay",
            self.glyph("DisplayIcon"),
            title.clone(),
            Some(desc.clone().into_any_element()),
            None,
            vec![mode],
            body,
        );
        SectionCard::new(element, [title, desc, wording("chosen"), wording("all")])
    }

    /// A display to check. The last one checked stays: without any, the
    /// monitor would follow the primary display, which has a choice of its
    /// own.
    fn display_row(
        &self,
        index: usize,
        display: Offered,
        chosen: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.nav.palette;
        let on = chosen.contains(&display.key);
        let last = on && chosen.len() == 1;
        let next = toggled(chosen, &display.key);
        Button::new(SharedString::from(format!("taskbar-display-{index}")))
            .h(px(ROW))
            .w_full()
            .flex()
            .items_center()
            .justify_start()
            .gap(px(8.))
            .px(px(8.))
            .rounded(px(4.))
            .text_size(theme::font(13.))
            .text_color(p.ink)
            .role(Role::CheckBox)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .accessibility_label(display.name.clone())
            .when(!last, |row| {
                row.hover(move |style| style.bg(p.hover))
                    .active(move |style| style.bg(p.press))
            })
            .disabled(last)
            .child(self.check_box(on, last))
            .child(div().min_w_0().truncate().child(display.name))
            .when(display.primary, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(theme::font(12.))
                        .text_color(p.muted)
                        .child(wording("primary")),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change_monitor(
                    MonitorPatch::Taskbar(TaskbarMonitorPatch::displays(next.clone())),
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::toggled;

    #[test]
    fn a_display_is_checked_after_the_others_and_unchecked_from_among_them() {
        let keys = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
        assert_eq!(toggled(&keys(&["a"]), "b"), keys(&["a", "b"]));
        assert_eq!(toggled(&keys(&["a", "b", "c"]), "b"), keys(&["a", "c"]));
    }
}
