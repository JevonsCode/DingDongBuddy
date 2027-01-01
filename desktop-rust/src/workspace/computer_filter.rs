//! One stable device selection for both clipboard surfaces.
use super::*;
use crate::{device_panel::DeviceModel, locale::ui, store::clip_computers::Origin};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct ComputerFilter {
    pub selected: String,
    profiles: BTreeMap<String, (bool, String)>,
    choices: Vec<(String, String)>,
}

impl ComputerFilter {
    pub fn label(&self) -> &str {
        self.choices
            .iter()
            .find(|(id, _)| id == &self.selected)
            .map_or("", |(_, label)| label)
    }
    pub fn visible(&self) -> bool {
        !self.choices.is_empty()
    }

    pub fn refresh(&mut self, store: &Store, scope: &str) -> anyhow::Result<()> {
        self.resolve(&store.clip_origins(scope)?);
        Ok(())
    }

    // The caller reloads both choices and cards on a pairing or label change.
    // Do not keep aliases from a previous database snapshot after unpairing.
    pub fn sync(&mut self, devices: &DeviceModel) -> bool {
        let next = devices
            .peers()
            .iter()
            .map(|p| {
                let remark = p.remark.trim();
                let label = if remark.is_empty() {
                    p.name.trim()
                } else {
                    remark
                };
                (p.id.clone(), (p.computer, label.to_owned()))
            })
            .collect::<BTreeMap<_, _>>();
        if next == self.profiles {
            return false;
        }
        self.profiles = next;
        self.choices.clear();
        true
    }

    fn resolve(&mut self, origins: &[Origin]) {
        self.choices.clear();
        for o in origins {
            let live = self.profiles.get(&o.id);
            if o.phone
                || live.map_or(
                    !o.computer && !o.id.starts_with("desktop-"),
                    |(computer, _)| !computer,
                )
            {
                continue;
            }
            let label = live
                .map(|(_, name)| name.as_str())
                .filter(|v| !v.is_empty())
                .unwrap_or(o.label.trim());
            if !label.is_empty() {
                self.choices.push((o.id.clone(), label.to_owned()));
            }
        }
        self.choices
            .sort_by_cached_key(|(_, name)| name.to_lowercase());
        if self.label().is_empty() {
            self.selected.clear();
        }
    }

    pub fn picker<T: 'static>(
        &self,
        p: Palette,
        w: &Window,
        c: &mut Context<T>,
        pick: fn(&mut T, String, &mut Context<T>),
    ) -> AnyElement {
        let width = 196.;
        let active = !self.selected.is_empty();
        let title = if active {
            self.label()
        } else {
            ui("来源电脑")
        };
        let ink = if active { p.accent } else { p.sub };
        let text = crate::panel::fitted_line(title, px(width - 47.), 12., FontWeight::NORMAL, w);
        let owner = c.weak_entity();
        let choices = self.choices.clone();
        let selected = self.selected.clone();
        div()
            .w(px(width))
            .flex_shrink_0()
            .child(
                compact_menu("clip-computer-filter", p)
                    .w_full()
                    .px(px(6.))
                    .bg(rgb(if active { p.selection } else { p.field }))
                    .when(text != title, |button| button.tooltip(title.to_owned()))
                    .child(
                        row()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .justify_center()
                            .gap(px(4.))
                            .child(icon("monitor", ink, 14.))
                            .child(label(text, 12., ink).min_w_0().truncate())
                            .child(icon("chevron-down", ink, 12.)),
                    )
                    .dropdown_menu(move |mut menu, w, _| {
                        menu = menu
                            .min_w(px(width - 2.))
                            .max_w(px(width - 2.))
                            .max_h(px(220.))
                            .scrollable(true);
                        for (id, name) in
                            std::iter::once((String::new(), ui("全部来源").to_owned()))
                                .chain(choices.iter().cloned())
                        {
                            let target = owner.clone();
                            let title = crate::panel::fitted_line(
                                &name,
                                px(width - 65.),
                                14.,
                                FontWeight::NORMAL,
                                w,
                            );
                            menu = menu.item(
                                PopupMenuItem::new(title).checked(id == selected).on_click(
                                    move |_, _, c| {
                                        let _ = target.update(c, |s, c| pick(s, id.clone(), c));
                                    },
                                ),
                            );
                        }
                        menu
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{ComputerFilter, Origin};
    #[test]
    fn unpair_while_open_drops_the_alias_and_keeps_only_recognized_computers() -> anyhow::Result<()>
    {
        let folder = tempfile::tempdir()?;
        let store = crate::store::Store::open(folder.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        tx.execute_batch("CREATE TABLE computer_devices(id TEXT PRIMARY KEY);
            CREATE TABLE device_details(id TEXT PRIMARY KEY, remark TEXT NOT NULL);
            INSERT INTO computer_devices VALUES('desk'),('desktop-two');
            INSERT INTO device_details VALUES('desk','First alias'),('desktop-two','Second alias');
            INSERT INTO items VALUES('clip','one','text','A','Synthetic','[]','Original',1,0,1,1);
            INSERT INTO items VALUES('clip','two','text','B','Synthetic','[]','Second',1,0,1,1);
            INSERT INTO item_meta(section,id,tags) VALUES('clip','one','[\"device-origin:desk\"]'),('clip','two','[\"device-origin:desktop-two\"]');")?;
        crate::store::refresh_search(&tx)?;
        tx.commit()?;
        let mut state = ComputerFilter {
            selected: "desk".into(),
            ..Default::default()
        };
        state.refresh(&store, "")?;
        assert_eq!(state.label(), "First alias");
        store.db.execute_batch(
            "BEGIN; DELETE FROM computer_devices; DELETE FROM device_details; COMMIT;",
        )?;
        state.refresh(&store, "")?;
        assert!(state.selected.is_empty());
        assert_eq!(state.choices, vec![("desktop-two".into(), "Second".into())]);
        Ok(())
    }

    #[test]
    fn renamed_unpaired_and_legacy_devices_use_correct_labels() {
        let mut state = ComputerFilter::default();
        let origins = [
            ("desktop-old", false, false),
            ("known", false, false),
            ("phone", false, true),
            ("custom", true, false),
            ("desktop-handset", false, true),
            ("unknown", false, false),
        ];
        let mut origins: Vec<Origin> = origins
            .into_iter()
            .map(|(id, computer, phone)| Origin {
                id: id.into(),
                label: "Received".into(),
                computer,
                phone,
            })
            .collect();
        state
            .profiles
            .insert("known".into(), (true, "Laptop".into()));
        state.selected = "known".into();
        state.resolve(&origins);
        assert_eq!(state.choices.len(), 3);
        assert_eq!(state.label(), "Laptop");
        state
            .profiles
            .insert("known".into(), (true, "New alias".into()));
        state.resolve(&origins);
        assert_eq!(state.selected, "known");
        assert_eq!(state.label(), "New alias");
        state.profiles.clear();
        state.resolve(&origins);
        assert!(state.selected.is_empty());
        assert_eq!(state.choices.len(), 2);
        origins.retain(|o| o.phone);
        state.resolve(&origins);
        assert!(!state.visible());
    }
}
