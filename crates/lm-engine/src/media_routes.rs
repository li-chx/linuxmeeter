//! Transient links for one external recording or playback stream per session.

use pipewire::core::CoreRc;
use pipewire::link::{Link, LinkListener, LinkState};
use pipewire::node::Node;
use pipewire::properties::properties;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use lm_protocol::{BusId, BusState, MediaKind};

use crate::links::LinkManager;
use crate::registry::GraphModel;

struct MediaLink {
    // Unsubscribe before dropping the bound proxy.
    _listener: LinkListener,
    _proxy: Link,
    ready: Rc<Cell<bool>>,
}

#[derive(Default)]
pub(crate) struct MediaRoutes {
    /// Every managed node name includes its stream direction and a session identifier.
    sessions: HashMap<String, (MediaKind, BTreeSet<BusId>)>,
    links: HashMap<u32, MediaLink>,
    /// Keeps an already running player advancing even when every bus is deselected.
    playback_clocks: HashMap<String, Node>,
}

fn valid_node(kind: MediaKind, name: &str) -> bool {
    let prefix = match kind {
        MediaKind::Record => "lm.media.record.",
        MediaKind::Playback => "lm.media.playback.",
    };
    let Some((pid, serial)) = name.strip_prefix(prefix).and_then(|s| s.split_once('.')) else {
        return false;
    };
    !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && pid.parse::<u32>().is_ok_and(|n| n > 0)
        && !serial.is_empty()
        && serial.bytes().all(|b| b.is_ascii_digit())
        && serial.parse::<u64>().is_ok()
}

impl MediaRoutes {
    pub(crate) fn observe_link(&mut self, id: u32, proxy: Link) {
        let ready = Rc::new(Cell::new(false));
        let flag = ready.clone();
        let listener = proxy
            .add_listener_local()
            .info(move |info| {
                flag.set(matches!(
                    info.state(),
                    LinkState::Paused | LinkState::Active
                ));
            })
            .register();
        self.links.insert(
            id,
            MediaLink {
                _listener: listener,
                _proxy: proxy,
                ready,
            },
        );
    }

    pub(crate) fn remove_link(&mut self, id: u32) -> bool {
        self.links.remove(&id).is_some()
    }

    fn linked(&self, output: u32, input: u32, graph: &GraphModel) -> bool {
        graph.links.values().any(|link| {
            (link.output_node, link.input_node) == (output, input)
                && self.links.get(&link.id).is_some_and(|l| l.ready.get())
        })
    }

    fn clock_ready(&self, name: &str, player: u32, graph: &GraphModel) -> bool {
        graph
            .node_by_name(name)
            .is_some_and(|sink| self.linked(player, sink.id, graph))
    }

    pub(crate) fn ready(
        &mut self,
        node: &str,
        require_link: bool,
        buses: &[BusState],
        graph: &GraphModel,
        core: &CoreRc,
        links: &mut LinkManager,
    ) -> bool {
        let Some(stream) = graph.node_by_name(node) else {
            return false;
        };
        let discard = format!("{node}.discard");
        if !require_link {
            let published = [MediaKind::Record, MediaKind::Playback]
                .iter()
                .any(|kind| valid_node(*kind, node) && stream.media_class == kind.node_class());
            return published
                && (!self.playback_clocks.contains_key(node)
                    || self.clock_ready(&discard, stream.id, graph));
        }
        let Some((kind, selected)) = self.sessions.get(node) else {
            return false;
        };
        let selected_ready = buses
            .iter()
            .filter(|b| selected.contains(&b.id))
            .any(|bus| {
                let peer = match kind {
                    MediaKind::Record => bus.tap_node(),
                    MediaKind::Playback => bus.in_node(),
                };
                let Some(peer) = graph.node_by_name(&peer) else {
                    return false;
                };
                let pair = match kind {
                    MediaKind::Record => (peer.id, stream.id),
                    MediaKind::Playback => (stream.id, peer.id),
                };
                self.linked(pair.0, pair.1, graph)
            });
        if !selected_ready || *kind == MediaKind::Record {
            return selected_ready;
        }

        // Starting a file player disconnected from the graph with always-process
        // enabled would consume its first frames before its selected bus links exist.
        // Only after negotiation attach an internal consumer, then wait for its link
        // before reporting ready. It never exposes an output port or connects to a device.
        if !self.playback_clocks.contains_key(node) {
            let props = properties! {
                "factory.name" => "support.null-audio-sink",
                "node.name" => discard.as_str(),
                "media.class" => MediaKind::Record.node_class(),
                "node.virtual" => "true",
                "node.autoconnect" => "false",
                "node.dont-fallback" => "true",
                "node.dont-reconnect" => "true",
                "object.linger" => "false",
                "audio.position" => "[ FL FR ]",
                "adapter.auto-port-config" => "{ mode = dsp monitor = false control = false position = preserve }",
            };
            let Ok(proxy) = core.create_object::<Node>("adapter", &props) else {
                return false;
            };
            self.playback_clocks.insert(node.into(), proxy);
            links.set_route(node, &discard, true);
            links.reconcile(core, graph);
        }
        self.clock_ready(&discard, stream.id, graph)
    }

    pub(crate) fn wrong_stream_class(&self, node: &str, class: &str) -> bool {
        self.sessions
            .get(node)
            .is_some_and(|(kind, _)| kind.node_class() != class)
    }

    pub(crate) fn uses(&self, bus: BusId) -> bool {
        self.sessions
            .values()
            .any(|(_, selected)| selected.contains(&bus))
    }

    pub(crate) fn set(
        &mut self,
        nodes: &[(MediaKind, String)],
        selected: Vec<BusId>,
        buses: &[BusState],
        links: &mut LinkManager,
    ) -> Result<(), String> {
        if nodes.iter().any(|(kind, node)| !valid_node(*kind, node)) {
            return Err("Invalid recording or playback stream name.".into());
        }
        let next: BTreeSet<_> = selected.into_iter().collect();
        if let Some(missing) = next.iter().find(|id| !buses.iter().any(|b| b.id == **id)) {
            return Err(format!("Output {missing} no longer exists."));
        }
        for (kind, node) in nodes {
            self.apply(*kind, node, &next, buses, links);
        }
        Ok(())
    }

    fn apply(
        &mut self,
        kind: MediaKind,
        node: &str,
        next: &BTreeSet<BusId>,
        buses: &[BusState],
        links: &mut LinkManager,
    ) {
        let empty = BTreeSet::new();
        let previous = self
            .sessions
            .get(node)
            .map(|(_, ids)| ids)
            .unwrap_or(&empty);
        for id in next.symmetric_difference(previous) {
            if let Some(bus) = buses.iter().find(|b| b.id == *id) {
                let enabled = next.contains(id);
                match kind {
                    MediaKind::Record => links.set_route(&bus.tap_node(), node, enabled),
                    MediaKind::Playback => links.set_route(node, &bus.in_node(), enabled),
                }
            }
        }
        if next.is_empty() {
            self.sessions.remove(node);
        } else {
            self.sessions.insert(node.into(), (kind, next.clone()));
        }
    }

    pub(crate) fn disconnected(&mut self, name: &str, links: &mut LinkManager) {
        if self.playback_clocks.remove(name).is_some() {
            links.remove_output(name);
        }
        if let Some((kind, _)) = self.sessions.remove(name) {
            match kind {
                MediaKind::Record => links.remove_input(name),
                MediaKind::Playback => links.remove_output(name),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bus(id: &str) -> BusState {
        BusState {
            id: id.parse().unwrap(),
            label: id.into(),
            target_hw_key: id.starts_with('A').then(|| "alsa_output.test".into()),
            online: true,
            gain_db: 0.0,
            mute: false,
            limiter: Default::default(),
        }
    }

    #[test]
    fn changes_owned_edges_only_and_rejects_invalid_selections_atomically() {
        let mut media = MediaRoutes::default();
        let mut links = LinkManager::default();
        let buses = [bus("A1"), bus("B12")];
        let (a, b) = (buses[0].id, buses[1].id);
        let record = "lm.media.record.101.0";
        let playback = "lm.media.playback.101.1";
        links.set_route("lm.strip.1.out", "lm.bus.a1.in", true);
        media
            .set(
                &[(MediaKind::Record, record.into())],
                vec![a, b, b],
                &buses,
                &mut links,
            )
            .unwrap();
        media
            .set(
                &[(MediaKind::Playback, playback.into())],
                vec![b],
                &buses,
                &mut links,
            )
            .unwrap();
        assert_eq!(links.desired().count(), 4);
        assert!(media
            .set(
                &[(MediaKind::Record, playback.into())],
                vec![a],
                &buses,
                &mut links
            )
            .is_err());
        assert!(media
            .set(
                &[(MediaKind::Playback, "alsa_input.mic".into())],
                vec![a],
                &buses,
                &mut links
            )
            .is_err());
        assert!(media
            .set(
                &[(MediaKind::Record, record.into())],
                vec!["A9".parse().unwrap()],
                &buses,
                &mut links
            )
            .is_err());
        assert_eq!(links.desired().count(), 4);
        media
            .set(
                &[(MediaKind::Record, record.into())],
                vec![a],
                &buses,
                &mut links,
            )
            .unwrap();
        assert!(media.uses(b), "playback still holds this bus");
        media.disconnected(playback, &mut links);
        assert!(!media.uses(b));
        assert!(media.uses(a));
        media
            .set(
                &[(MediaKind::Record, record.into())],
                Vec::new(),
                &buses,
                &mut links,
            )
            .unwrap();
        media
            .set(
                &[(MediaKind::Record, record.into())],
                Vec::new(),
                &buses,
                &mut links,
            )
            .unwrap();
        assert_eq!(
            links.desired().collect::<Vec<_>>(),
            [&("lm.strip.1.out".into(), "lm.bus.a1.in".into())]
        );
    }
}
