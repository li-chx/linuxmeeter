//! Structural output edits on a candidate profile, before touching the PipeWire graph.

use lm_protocol::{BusEdit, BusId, BusKind, BusState};

use crate::persist::Profile;

fn label_for(profile: &Profile, label: &str, except: Option<BusId>) -> Result<String, String> {
    if label.chars().any(char::is_control) {
        return Err("Output name cannot contain control characters.".into());
    }
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 48 {
        return Err("Enter an output name between 1 and 48 characters.".into());
    }
    if profile
        .buses
        .iter()
        .any(|b| Some(b.id) != except && b.label.trim() == label)
    {
        return Err("An output with that name already exists.".into());
    }
    Ok(label.into())
}

pub(crate) fn apply(
    profile: &mut Profile,
    edit: &BusEdit,
    has_sink: impl Fn(&str) -> bool,
) -> Result<BusId, String> {
    match edit {
        BusEdit::Add {
            kind,
            label,
            hw_key,
        } => {
            let label = label_for(profile, label, None)?;
            match (kind, hw_key) {
                (BusKind::Hardware, Some(name)) if has_sink(name) => {}
                (BusKind::Hardware, _) => {
                    return Err("Select an available hardware output device.".into())
                }
                (BusKind::Virtual, Some(_)) => {
                    return Err("A virtual output cannot select a hardware device.".into())
                }
                (BusKind::Virtual, None) => {}
            }
            let last = profile.last_bus_numbers.entry(*kind).or_default();
            let next = last
                .checked_add(1)
                .ok_or("No more output IDs are available.")?;
            let id = BusId::new(*kind, next).expect("checked increment is positive");
            *last = next;
            let position = profile
                .buses
                .iter()
                .position(|b| b.id.kind() > *kind)
                .unwrap_or(profile.buses.len());
            profile.buses.insert(
                position,
                BusState {
                    id,
                    label,
                    target_hw_key: hw_key.clone(),
                    online: true,
                    gain_db: 0.0,
                    mute: false,
                    limiter: Default::default(),
                },
            );
            for strip in &mut profile.strips {
                strip.routes.insert(id, false);
            }
            Ok(id)
        }
        BusEdit::Rename { bus, label } => {
            let index = profile
                .buses
                .iter()
                .position(|b| b.id == *bus)
                .ok_or("Output no longer exists.")?;
            if profile.buses[index].label != *label {
                profile.buses[index].label = label_for(profile, label, Some(*bus))?;
            }
            Ok(*bus)
        }
        BusEdit::Remove { bus } => {
            let index = profile
                .buses
                .iter()
                .position(|b| b.id == *bus)
                .ok_or("Output no longer exists.")?;
            profile.buses.remove(index);
            for strip in &mut profile.strips {
                strip.routes.remove(bus);
            }
            Ok(*bus)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{persist::Profile, strip_edit};
    use lm_protocol::{StripEdit, StripKind};
    use std::collections::BTreeMap;

    fn profile() -> Profile {
        Profile {
            last_bus_numbers: BTreeMap::new(),
            last_strip_id: 0,
            take_default_output: false,
            strips: Vec::new(),
            buses: Vec::new(),
        }
    }

    #[test]
    fn numbers_and_routes_survive_restart_and_deleted_a1_stays_disconnected() {
        let mut p = profile();
        let add = |kind, label: &str| BusEdit::Add {
            kind,
            label: label.into(),
            hw_key: (kind == BusKind::Hardware).then(|| "alsa_output.speaker".into()),
        };
        let a1 = apply(&mut p, &add(BusKind::Hardware, "One"), |_| true).unwrap();
        let b1 = apply(&mut p, &add(BusKind::Virtual, "Two"), |_| true).unwrap();
        let new_strip = |name: &str| StripEdit::Add {
            kind: StripKind::Virtual,
            label: name.into(),
            hw_key: None,
        };
        strip_edit::apply(&mut p, &new_strip("Music"), |_| false).unwrap();
        assert!(p.strips[0].routes[&a1]);
        assert!(!p.strips[0].routes[&b1]);
        p.strips[0].routes.insert(b1, true);
        let a2 = apply(&mut p, &add(BusKind::Hardware, "Three"), |_| true).unwrap();
        assert_eq!(
            p.buses.iter().map(|b| b.id).collect::<Vec<_>>(),
            [a1, a2, b1]
        );
        assert!(!p.strips[0].routes[&a2]);
        let before = p.buses[1].clone();
        assert!(apply(
            &mut p,
            &BusEdit::Rename {
                bus: a2,
                label: " Two ".into()
            },
            |_| false
        )
        .is_err());
        assert_eq!(p.buses[1], before);
        apply(&mut p, &BusEdit::Remove { bus: a1 }, |_| false).unwrap();
        assert!(!p.strips[0].routes.contains_key(&a1));
        assert!(p.strips[0].routes[&b1]);
        let mut p: Profile = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
        strip_edit::apply(&mut p, &new_strip("Other"), |_| false).unwrap();
        assert!(p
            .strips
            .last()
            .unwrap()
            .routes
            .values()
            .all(|enabled| !enabled));
        let a3 = apply(&mut p, &add(BusKind::Hardware, "Four"), |_| true).unwrap();
        assert_eq!(a3.to_string(), "A3");
    }
}
