//! Validate strip edits against the current profile without touching the live graph.

use lm_protocol::{BusId, StripEdit, StripId, StripKind, StripState};

use crate::persist::Profile;

pub(crate) fn default_strip(strips: &[StripState]) -> Option<&StripState> {
    strips.iter().find(|s| s.kind == StripKind::Virtual)
}

fn label_for(
    strips: &[StripState],
    label: &str,
    except: Option<StripId>,
) -> Result<String, String> {
    if label.chars().any(char::is_control) {
        return Err("Input name cannot contain control characters.".into());
    }
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 48 {
        return Err("Enter an input name between 1 and 48 characters.".into());
    }
    if strips
        .iter()
        .any(|s| Some(s.id) != except && s.label.trim() == label)
    {
        return Err("An input with that name already exists.".into());
    }
    Ok(label.into())
}

pub(crate) fn apply(
    profile: &mut Profile,
    edit: &StripEdit,
    has_source: impl Fn(&str) -> bool,
) -> Result<StripId, String> {
    match edit {
        StripEdit::Add {
            kind,
            label,
            hw_key,
        } => {
            let label = label_for(&profile.strips, label, None)?;
            match (kind, hw_key) {
                (StripKind::Virtual, Some(_)) => {
                    return Err("A virtual input cannot select a capture device.".into())
                }
                (StripKind::Hardware, Some(key)) if !has_source(key) => {
                    return Err("The selected capture device is unavailable.".into());
                }
                _ => {}
            }
            let id = profile
                .last_strip_id
                .checked_add(1)
                .ok_or("No more input IDs are available.")?;
            let routes = profile.buses.iter().map(|b| b.id)
                .map(|bus| (bus, *kind == StripKind::Virtual && bus == BusId::A1))
                .collect();
            profile.strips.push(StripState {
                id,
                kind: *kind,
                label,
                hw_key: hw_key.clone(),
                online: *kind == StripKind::Virtual || hw_key.is_some(),
                gain_db: 0.0,
                mute: false,
                solo: false,
                routes,
                gate: Default::default(),
                comp: Default::default(),
                eq: Default::default(),
            });
            profile.last_strip_id = id;
            Ok(id)
        }
        StripEdit::Rename { strip, label } => {
            let index = profile
                .strips
                .iter()
                .position(|s| s.id == *strip)
                .ok_or("Input no longer exists.")?;
            if profile.strips[index].label != label.trim() {
                let label = label_for(&profile.strips, label, Some(*strip))?;
                profile.strips[index].label = label;
            } else if label.chars().any(char::is_control) {
                return Err("Input name cannot contain control characters.".into());
            }
            Ok(*strip)
        }
        StripEdit::Remove { strip } => {
            let index = profile
                .strips
                .iter()
                .position(|s| s.id == *strip)
                .ok_or("Input no longer exists.")?;
            profile.strips.remove(index);
            if default_strip(&profile.strips).is_none() {
                profile.take_default_output = false;
            }
            Ok(*strip)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Profile {
        Profile {
            last_strip_id: 12,
            last_bus_numbers: Default::default(),
            strips: Vec::new(),
            buses: vec![lm_protocol::BusState {
                id: BusId::A1, label: "Speakers".into(), target_hw_key: Some("alsa_output.speaker".into()),
                online: true, gain_db: 0.0, mute: false, limiter: Default::default(),
            }],
            take_default_output: false,
        }
    }

    fn add(
        p: &mut Profile,
        kind: StripKind,
        label: &str,
        device: Option<&str>,
    ) -> Result<StripId, String> {
        apply(
            p,
            &StripEdit::Add {
                kind,
                label: label.into(),
                hw_key: device.map(str::to_owned),
            },
            |key| key == "alsa_input.mic",
        )
    }

    #[test]
    fn hardware_is_unrouted_even_with_a_source_and_virtual_routes_only_to_a1() {
        let mut p = profile();
        add(&mut p, StripKind::Hardware, "Mic", None).unwrap();
        assert!(!p.strips[0].online);
        add(&mut p, StripKind::Hardware, "Mic 2", Some("alsa_input.mic")).unwrap();
        assert!(p.strips[1].online);
        assert!(p.strips[..2]
            .iter()
            .all(|s| s.routes.values().all(|&on| !on)));
        add(&mut p, StripKind::Virtual, "Game", None).unwrap();
        assert_eq!(
            p.strips[2]
                .routes
                .iter()
                .filter(|(_, on)| **on)
                .map(|(b, _)| *b)
                .collect::<Vec<_>>(),
            [BusId::A1]
        );
        assert!(add(
            &mut p,
            StripKind::Hardware,
            "Invalid",
            Some("alsa_output.speaker")
        )
        .is_err());
        assert!(add(
            &mut p,
            StripKind::Virtual,
            "Invalid",
            Some("alsa_input.mic")
        )
        .is_err());
        assert_eq!(p.last_strip_id, 15);
    }

    #[test]
    fn rename_preserves_all_settings_and_id_and_handles_unicode() {
        let mut p = profile();
        let id = add(&mut p, StripKind::Virtual, "System", None).unwrap();
        p.strips[0].gain_db = -12.0;
        p.strips[0].solo = true;
        p.strips[0].routes.insert(BusId::A2, true);
        let mut expected = p.strips[0].clone();
        expected.label = "游戏".into();
        apply(
            &mut p,
            &StripEdit::Rename {
                strip: id,
                label: " 游戏 ".into(),
            },
            |_| false,
        )
        .unwrap();
        assert_eq!(p.strips[0], expected);
        for label in ["   ", "游戏", "bad\nname", &"机".repeat(49)] {
            assert!(add(&mut p, StripKind::Virtual, label, None).is_err());
        }
        assert!(add(&mut p, StripKind::Virtual, &"机".repeat(48), None).is_ok());
    }

    #[test]
    fn deletion_updates_takeover_without_reusing_a_deleted_sink_id() {
        let mut p = profile();
        let first = add(&mut p, StripKind::Virtual, "System", None).unwrap();
        let next = add(&mut p, StripKind::Virtual, "Game", None).unwrap();
        p.take_default_output = true;
        apply(&mut p, &StripEdit::Remove { strip: first }, |_| false).unwrap();
        assert_eq!(default_strip(&p.strips).unwrap().id, next);
        assert!(p.take_default_output);
        apply(&mut p, &StripEdit::Remove { strip: next }, |_| false).unwrap();
        assert!(!p.take_default_output);
        let mut p = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
        assert!(add(&mut p, StripKind::Virtual, "New", None).unwrap() > next);
        assert!(apply(&mut p, &StripEdit::Remove { strip: next }, |_| false).is_err());
    }
}
