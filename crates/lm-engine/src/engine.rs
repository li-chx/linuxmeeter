//! The assembled engine: one thread owning the PipeWire main loop, driven by
//! [`EngineCommand`]s, emitting [`EngineEvent`]s.
//!
//! Everything the spikes proved lives here: in-process filter-chain modules
//! (strips/buses), the link reconciler (routing matrix + meter taps), Props
//! pods for volume/mute/DSP params, and the 30 Hz meter drain.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use lm_protocol::{
    AppState, BusEdit, BusId, BusKind, BusState, CompParams, DeviceInfo, EngineCommand, EngineEvent, EqParams,
    GateParams, LimiterParams, MediaKind, StripEdit, StripId, StripKind, StripState, Target,
};
use pipewire::context::ContextRc;
use pipewire::core::CoreRc;
use pipewire::main_loop::MainLoopRc;
use pipewire::metadata::Metadata;
use pipewire::node::Node;
use pipewire::proxy::Listener as ProxyListener;
use pipewire::types::ObjectType;

use crate::filterchain::{bus_args, hardware_strip_args, virtual_strip_args, LoadedModule};
use crate::links::LinkManager;
use crate::meter::MeterTap;
use crate::{bus_edit, params, strip_edit};
use crate::media_routes::MediaRoutes;
use crate::persist::Profile;
use crate::registry::{parse, GraphModel};

pub struct EngineHandle {
    pub cmd_tx: pipewire::channel::Sender<EngineCommand>,
    pub evt_rx: mpsc::Receiver<EngineEvent>,
    /// Join after Shutdown so plugin teardown completes before process exit.
    pub thread: std::thread::JoinHandle<()>,
}

pub fn spawn() -> EngineHandle {
    let (cmd_tx, cmd_rx) = pipewire::channel::channel::<EngineCommand>();
    let (evt_tx, evt_rx) = mpsc::channel::<EngineEvent>();
    let thread = std::thread::Builder::new()
        .name("lm-engine".into())
        .spawn(move || {
            if let Err(e) = run(cmd_rx, evt_tx) {
                tracing::error!("engine thread died: {e}");
            }
        })
        .expect("spawn engine thread");
    EngineHandle { cmd_tx, evt_rx, thread }
}

struct Engine {
    context: ContextRc,
    core: CoreRc,
    evt_tx: mpsc::Sender<EngineEvent>,
    app: AppState,
    model: GraphModel,
    links: LinkManager,
    media_routes: MediaRoutes,
    last_bus_numbers: BTreeMap<BusKind, u32>,
    strip_modules: HashMap<StripId, LoadedModule>,
    bus_modules: HashMap<BusId, LoadedModule>,
    last_strip_id: StripId,
    strip_taps: HashMap<StripId, MeterTap>,
    bus_taps: HashMap<BusId, MeterTap>,
    /// Control-node name -> bound proxy (Props target for volume/mute/DSP).
    nodes: HashMap<String, (u32, Node)>,
    /// Names we want to bind when they appear.
    wanted_controls: HashSet<String>,
    /// Keep metadata proxy + listener alive.
    metadata: Option<(Metadata, Box<dyn ProxyListener>)>,
    default_sink: Option<String>,
    default_source: Option<String>,
    built: bool,
    dirty: bool,
    seq: u32,
    /// Whether the 30 Hz drain emits. Off while the window is hidden.
    meters_on: bool,
}

impl Engine {
    fn send_state(&mut self) {
        self.refresh_devices();
        self.dirty = true;
        let _ = self.evt_tx.send(EngineEvent::State(self.app.clone()));
    }

    fn profile(&self) -> Profile {
        Profile {
            last_bus_numbers: self.last_bus_numbers.clone(),
            last_strip_id: self.last_strip_id,
            take_default_output: self.app.take_default_output,
            strips: self.app.strips.clone(),
            buses: self.app.buses.clone(),
        }
    }

    fn save_now(&mut self) {
        if !self.built {
            return;
        }
        if let Err(e) = crate::persist::save_profile(&self.app.profile_name, &self.profile()) {
            tracing::warn!("profile save failed: {e}");
            return;
        }
        let _ = crate::persist::save_config(&crate::persist::Config {
            last_profile: self.app.profile_name.clone(),
        });
        self.dirty = false;
    }

    fn refresh_devices(&mut self) {
        let mut devices: Vec<DeviceInfo> = self
            .model
            .nodes
            .values()
            .filter(|n| {
                (n.media_class == "Audio/Sink" || n.media_class == "Audio/Source")
                    && (n.name.starts_with("alsa_") || n.name.starts_with("bluez_"))
            })
            .map(|n| DeviceInfo {
                node_name: n.name.clone(),
                description: n.description.clone(),
                media_class: n.media_class.clone(),
                serial: n.serial,
                channels: 2,
            })
            .collect();
        devices.sort_by(|a, b| a.node_name.cmp(&b.node_name));
        self.app.devices = devices;
    }

    // ---- graph construction -------------------------------------------------

    fn build_graph(&mut self) {
        if self.built {
            return;
        }
        let profile_name = crate::persist::load_config().last_profile;
        if let Some(p) = crate::persist::load_profile(&profile_name) {
            self.last_bus_numbers = p.last_bus_numbers;
            self.last_strip_id = p.last_strip_id;
            self.app.strips = p.strips;
            self.app.buses = p.buses;
            self.app.take_default_output = p.take_default_output;
            self.app.profile_name = profile_name;
            for s in &mut self.app.strips {
                if s.kind == StripKind::Hardware {
                    s.online = s
                        .hw_key
                        .as_deref()
                        .is_some_and(|k| self.model.nodes.values().any(|n| n.name == k));
                }
            }
            self.finish_build();
            return;
        }
        let default_sink = self
            .default_sink
            .clone()
            .or_else(|| self.first_node("Audio/Sink"));
        let Some(default_sink) = default_sink else {
            tracing::warn!("no audio sink found yet; deferring graph build");
            return;
        };
        let default_source = self.default_source.clone().or_else(|| self.first_node("Audio/Source"));
        let second_sink = self
            .model
            .nodes
            .values()
            .filter(|n| n.media_class == "Audio/Sink" && n.name.starts_with("alsa_output") && n.name != default_sink)
            .map(|n| n.name.clone())
            .next();

        // Default mixer: safe routes only (mic never feeds speakers by default).
        let mut strips = Vec::new();
        let mut next_id: StripId = 1;
        if let Some(src) = &default_source {
            strips.push(StripState {
                id: next_id,
                kind: StripKind::Hardware,
                label: "Mic".into(),
                hw_key: Some(src.clone()),
                online: true,
                gain_db: 0.0,
                mute: false,
                solo: false,
                routes: routes(&[BusId::B1]),
                gate: GateParams::default(),
                comp: CompParams::default(),
                eq: EqParams::default(),
            });
            next_id += 1;
        }
        for (label, on) in [("System", vec![BusId::A1]), ("Music", vec![BusId::A1]), ("Chat", vec![BusId::A1, BusId::B1])] {
            strips.push(StripState {
                id: next_id,
                kind: StripKind::Virtual,
                label: label.into(),
                hw_key: None,
                online: true,
                gain_db: 0.0,
                mute: false,
                solo: false,
                routes: routes(&on),
                gate: GateParams::default(),
                comp: CompParams::default(),
                eq: EqParams::default(),
            });
            next_id += 1;
        }
        let buses = vec![
            bus(BusId::A1, "Speakers", Some(default_sink.clone())),
            bus(BusId::A2, "Headphones", Some(second_sink.unwrap_or(default_sink))),
            bus(BusId::B1, "Stream Mic", None),
            bus(BusId::B2, "Aux", None),
        ];
        self.last_bus_numbers = BTreeMap::from([(BusKind::Hardware, 2), (BusKind::Virtual, 2)]);
        self.last_strip_id = next_id - 1;
        self.app.strips = strips;
        self.app.buses = buses;
        self.app.profile_name = "Default".into();
        self.finish_build();
    }

    /// Loads modules, routes, and taps for whatever `self.app` describes.
    fn finish_build(&mut self) {
        // Load modules.
        for strip in self.app.strips.clone() {
            self.load_strip_module(&strip);
        }
        for b in self.app.buses.clone() {
            self.load_bus_module(&b);
        }

        // Routing matrix.
        for strip in &self.app.strips {
            for (bus_id, on) in &strip.routes {
                if *on {
                    if let Some(b) = self.app.buses.iter().find(|b| b.id == *bus_id) {
                        self.links.set_route(&strip.out_node(), &b.in_node(), true);
                    }
                }
            }
        }

        // Meter taps (linked through the same reconciler).
        for strip in &self.app.strips {
            match MeterTap::new(self.core.clone(), &format!("s{}", strip.id)) {
                Ok(tap) => {
                    self.links.set_route(&strip.out_node(), &tap.node_name.clone(), true);
                    self.strip_taps.insert(strip.id, tap);
                }
                Err(e) => tracing::warn!("strip tap failed: {e}"),
            }
        }
        for b in &self.app.buses {
            match MeterTap::new(self.core.clone(), &format!("b{}", b.id).to_ascii_lowercase()) {
                Ok(tap) => {
                    self.links.set_route(&b.tap_node(), &tap.node_name.clone(), true);
                    self.bus_taps.insert(b.id, tap);
                }
                Err(e) => tracing::warn!("bus tap failed: {e}"),
            }
        }

        self.built = true;
        self.reconcile();
        if self.app.take_default_output {
            self.apply_default_output(true);
        }
        self.send_state();
        self.save_now(); // ensure the profile file exists from first launch
        tracing::info!("graph built: {} strips, {} buses", self.app.strips.len(), self.app.buses.len());
    }

    fn make_strip_module(&self, strip: &StripState) -> Result<Option<LoadedModule>, String> {
        let args = match strip.kind {
            StripKind::Virtual => virtual_strip_args(&strip.node_base(), &strip.label, false),
            StripKind::Hardware => {
                let Some(hw) = &strip.hw_key else { return Ok(None) };
                hardware_strip_args(&strip.node_base(), &strip.label, hw)
            }
        };
        LoadedModule::load(&self.context, "libpipewire-module-filter-chain", &args)
            .map(Some)
            .map_err(|e| format!("Could not create input '{}': {e}", strip.label))
    }

    fn load_strip_module(&mut self, strip: &StripState) {
        match self.make_strip_module(strip) {
            Ok(Some(module)) => {
                self.strip_modules.insert(strip.id, module);
                self.wanted_controls.insert(strip.control_node());
            }
            Ok(None) => {}
            Err(e) => tracing::error!("{e}"),
        }
    }

    fn make_bus_module(&self, bus: &BusState) -> Result<LoadedModule, String> {
        let target = match bus.id.kind() {
            BusKind::Hardware => Some(bus.target_hw_key.as_deref().ok_or("Hardware output has no selected device.")?),
            BusKind::Virtual => None,
        };
        let args = bus_args(&bus.node_base(), &bus.label, target);
        LoadedModule::load(&self.context, "libpipewire-module-filter-chain", &args)
            .map_err(|e| format!("Could not create output '{}': {e}", bus.label))
    }

    fn load_bus_module(&mut self, bus: &BusState) {
        match self.make_bus_module(bus) {
            Ok(module) => {
                self.bus_modules.insert(bus.id, module);
                self.wanted_controls.insert(bus.in_node());
            }
            Err(e) => tracing::error!("{e}"),
        }
    }

    /// Tear down and re-create a strip's filter-chain (e.g. new capture
    /// device). Node names stay identical, so the LinkManager's desired routes
    /// and the meter tap re-link automatically as the new ports appear.
    fn reload_strip(&mut self, id: StripId) {
        let Some(strip) = self.app.strips.iter().find(|s| s.id == id).cloned() else { return };
        self.nodes.remove(&strip.control_node());
        self.strip_modules.remove(&id); // drop unloads the old module
        self.load_strip_module(&strip);
        self.reconcile();
    }

    fn first_node(&self, class: &str) -> Option<String> {
        self.model
            .nodes
            .values()
            .filter(|n| n.media_class == class && n.name.starts_with("alsa_"))
            .map(|n| n.name.clone())
            .next()
    }

    fn reconcile(&mut self) {
        let Engine { links, core, model, .. } = self;
        links.reconcile(core, model);
    }

    // ---- param application --------------------------------------------------

    fn set_props(&self, node_name: &str, bytes: &[u8]) {
        let Some((_, node)) = self.nodes.get(node_name) else { return };
        if let Some(pod) = libspa::pod::Pod::from_bytes(bytes) {
            node.set_param(libspa::param::ParamType::Props, 0, pod);
        }
    }

    fn apply_gain(&self, target: Target) {
        let (node, db) = match target {
            Target::Strip { strip } => match self.app.strips.iter().find(|s| s.id == strip) {
                Some(s) => (s.control_node(), s.gain_db),
                None => return,
            },
            Target::Bus { bus } => match self.app.buses.iter().find(|b| b.id == bus) {
                Some(b) => (b.in_node(), b.gain_db),
                None => return,
            },
        };
        let lin = if db == f32::NEG_INFINITY || db <= -71.0 { 0.0 } else { params::db_to_linear(db) };
        self.set_props(&node, &params::channel_volumes(lin));
    }

    /// Mutes are solo-aware: any active solo silences every non-solo strip.
    fn apply_strip_mutes(&self) {
        let any_solo = self.app.strips.iter().any(|s| s.solo);
        for s in &self.app.strips {
            let effective = s.mute || (any_solo && !s.solo);
            self.set_props(&s.control_node(), &params::mute(effective));
        }
    }

    fn apply_bus_mute(&self, bus: BusId) {
        if let Some(b) = self.app.buses.iter().find(|b| b.id == bus) {
            self.set_props(&b.in_node(), &params::mute(b.mute));
        }
    }

    fn apply_gate(&self, strip: &StripState) {
        let g = &strip.gate;
        let pairs: Vec<(&str, f32)> = vec![
            ("gate:enabled", g.enabled as u32 as f32),
            ("gate:gt", params::db_to_linear(g.threshold_db)),
            ("gate:at", g.attack_ms),
            ("gate:rt", g.release_ms),
            ("gate:hold", g.hold_ms),
        ];
        self.set_props(&strip.control_node(), &params::filter_params(&pairs));
    }

    fn apply_comp(&self, strip: &StripState) {
        let c = &strip.comp;
        let pairs: Vec<(&str, f32)> = vec![
            ("comp:enabled", c.enabled as u32 as f32),
            ("comp:al", params::db_to_linear(c.threshold_db)),
            ("comp:cr", c.ratio),
            ("comp:at", c.attack_ms),
            ("comp:rt", c.release_ms),
            ("comp:mk", params::db_to_linear(c.makeup_db)),
        ];
        self.set_props(&strip.control_node(), &params::filter_params(&pairs));
    }

    fn apply_limiter(&self, bus: &BusState) {
        let l = &bus.limiter;
        let pairs: Vec<(&str, f32)> = vec![
            ("lim:enabled", l.enabled as u32 as f32),
            ("lim:th", params::db_to_linear(l.threshold_db)),
            ("lim:rt", l.release_ms),
        ];
        self.set_props(&bus.in_node(), &params::filter_params(&pairs));
    }

    fn apply_eq(&self, strip: &StripState) {
        let e = &strip.eq;
        let mut pairs: Vec<(String, f32)> = vec![("eq:enabled".into(), e.enabled as u32 as f32)];
        for (i, band) in e.bands.iter().enumerate().take(8) {
            pairs.push((format!("eq:ft_{i}"), band.kind.lsp_filter_type()));
            pairs.push((format!("eq:f_{i}"), band.freq_hz.clamp(10.0, 24000.0)));
            pairs.push((format!("eq:g_{i}"), params::db_to_linear(band.gain_db)));
            pairs.push((format!("eq:q_{i}"), band.q.clamp(0.0, 100.0)));
        }
        let borrowed: Vec<(&str, f32)> = pairs.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        self.set_props(&strip.control_node(), &params::filter_params(&borrowed));
    }

    /// Push the full parameter set for whichever strip/bus owns `node_name`.
    fn apply_all_for(&self, node_name: &str) {
        if let Some(s) = self.app.strips.iter().find(|s| s.control_node() == node_name) {
            self.apply_gain(Target::Strip { strip: s.id });
            self.apply_gate(s);
            self.apply_comp(s);
            self.apply_eq(s);
            self.apply_strip_mutes();
        }
        if let Some(b) = self.app.buses.iter().find(|b| b.in_node() == node_name) {
            self.apply_gain(Target::Bus { bus: b.id });
            self.apply_limiter(b);
            self.apply_bus_mute(b.id);
        }
    }

    /// Stage resources and the profile before retiring any live nodes. Filter-chain module
    /// arguments own the node descriptions, so a rename replaces only this one module.
    fn edit_strip(&mut self, edit: StripEdit) -> Result<StripId, String> {
        if !self.built {
            return Err("The mixer is still starting.".into());
        }
        let mut profile = self.profile();
        let id = strip_edit::apply(&mut profile, &edit, |name| {
            self.model.node_by_name(name).is_some_and(|n| {
                n.media_class == "Audio/Source" && (n.name.starts_with("alsa_") || n.name.starts_with("bluez_"))
            })
        })?;
        let old = self.app.strips.iter().find(|s| s.id == id);
        let updated = profile.strips.iter().find(|s| s.id == id);
        if matches!(edit, StripEdit::Rename { .. }) && old == updated {
            return Ok(id);
        }
        let old_default = strip_edit::default_strip(&self.app.strips).map(|s| s.id);
        let next_default = strip_edit::default_strip(&profile.strips).map(|s| s.id);
        let retarget_default = self.app.take_default_output && old_default != next_default;
        if retarget_default && self.metadata.is_none() {
            return Err("The system default output is unavailable.".into());
        }
        let module = match updated {
            Some(s) => self.make_strip_module(s)?,
            None => None,
        };
        let tap = if matches!(edit, StripEdit::Add { .. }) {
            Some(MeterTap::new(self.core.clone(), &format!("s{id}"))
                .map_err(|e| format!("Could not create the input meter: {e}"))?)
        } else {
            None
        };
        crate::persist::save_profile(&self.app.profile_name, &profile)
            .map_err(|e| format!("Could not save the input change: {e}"))?;

        if let Some(s) = old {
            self.nodes.remove(&s.control_node());
            self.wanted_controls.remove(&s.control_node());
        }
        if let Some(s) = updated {
            if let Some(module) = module {
                self.strip_modules.insert(id, module);
                self.wanted_controls.insert(s.control_node());
            }
            if let Some(tap) = tap {
                self.links.set_route(&s.out_node(), &tap.node_name, true);
                self.strip_taps.insert(id, tap);
                for bus in &self.app.buses {
                    if s.routes.get(&bus.id) == Some(&true) {
                        self.links.set_route(&s.out_node(), &bus.in_node(), true);
                    }
                }
            }
        } else if let Some(s) = old {
            self.links.remove_output(&s.out_node());
            self.strip_taps.remove(&id);
        }
        self.app.strips = profile.strips;
        self.last_strip_id = profile.last_strip_id;
        if retarget_default {
            self.apply_default_output(profile.take_default_output);
        }
        if matches!(edit, StripEdit::Remove { .. }) {
            self.strip_modules.remove(&id);
            self.apply_strip_mutes();
        }
        self.reconcile();
        self.send_state();
        Ok(id)
    }

    fn is_physical_sink(&self, name: &str) -> bool {
        self.model.node_by_name(name).is_some_and(|n|
            n.media_class == "Audio/Sink" && (name.starts_with("alsa_") || name.starts_with("bluez_")))
    }

    fn edit_bus(&mut self, edit: BusEdit) -> Result<BusId, String> {
        if !self.built {
            return Err("The mixer is still starting.".into());
        }
        if let BusEdit::Remove { bus } = &edit {
            if self.media_routes.uses(*bus) {
                return Err(format!("Output {bus} is selected for recording or playback. Deselect it first."));
            }
        }
        let mut profile = self.profile();
        let id = bus_edit::apply(&mut profile, &edit, |s| self.is_physical_sink(s))?;
        let old = self.app.buses.iter().find(|b| b.id == id);
        let updated = profile.buses.iter().find(|b| b.id == id);
        if matches!(edit, BusEdit::Rename { .. }) && old == updated {
            return Ok(id);
        }

        let module = updated.map(|bus| self.make_bus_module(bus)).transpose()?;
        let tap = if matches!(edit, BusEdit::Add { .. }) {
            Some(MeterTap::new(self.core.clone(), &format!("b{id}").to_ascii_lowercase())
                .map_err(|e| format!("Could not create the output meter: {e}"))?)
        } else {
            None
        };
        crate::persist::save_profile(&self.app.profile_name, &profile)
            .map_err(|e| format!("Could not save the output change: {e}"))?;
        if let Some(old) = old {
            self.nodes.remove(&old.in_node());
            self.wanted_controls.remove(&old.in_node());
        }
        if let (Some(bus), Some(module)) = (updated, module) {
            self.bus_modules.insert(id, module);
            self.wanted_controls.insert(bus.in_node());
            if let Some(tap) = tap {
                self.links.set_route(&bus.tap_node(), &tap.node_name, true);
                self.bus_taps.insert(id, tap);
            }
        } else if let Some(bus) = old {
            self.links.remove_input(&bus.in_node());
            self.links.remove_output(&bus.tap_node());
            self.bus_taps.remove(&id);
            self.bus_modules.remove(&id);
        }
        self.app.buses = profile.buses;
        self.app.strips = profile.strips;
        self.last_bus_numbers = profile.last_bus_numbers;
        self.reconcile();
        self.send_state();
        Ok(id)
    }

    fn set_media_routes(
        &mut self,
        nodes: Vec<(MediaKind, String)>,
        buses: Vec<BusId>,
        require_published: bool,
    ) -> Result<(), String> {
        if !buses.is_empty() {
            if !self.built { return Err("The mixer is still starting.".into()); }
            for (kind, name) in &nodes {
                match self.model.node_by_name(name) {
                    Some(n) if n.media_class != kind.node_class() => {
                        return Err("Unexpected PipeWire stream type.".into());
                    }
                    None if require_published => return Err("Media stream is no longer available.".into()),
                    _ => {}
                }
            }
            if let Some(bus) = buses.iter().find(|id| !self.bus_modules.contains_key(id)) {
                return Err(format!("Output {bus} is unavailable."));
            }
        }
        let closing = !require_published && buses.is_empty();
        self.media_routes.set(&nodes, buses, &self.app.buses, &mut self.links)?;
        if closing {
            for (_, name) in nodes {
                self.media_routes.disconnected(&name, &mut self.links);
            }
        }
        self.reconcile();
        Ok(())
    }

    // ---- command handling ---------------------------------------------------

    fn handle(&mut self, cmd: EngineCommand) {
        match cmd {
            EngineCommand::MediaReady { node, require_link, reply } => {
                let _ = reply.send(self.media_routes.ready(&node, require_link, &self.app.buses, &self.model, &self.core, &mut self.links));
            }
            EngineCommand::EditBus { edit, reply } => {
                let _ = reply.send(self.edit_bus(edit));
            }
            EngineCommand::SetMediaRoutes { kind, node, buses, reply } => {
                // Startup reserves links before the client publishes its stream.
                let _ = reply.send(self.set_media_routes(vec![(kind, node)], buses, false));
            }
            EngineCommand::SetSharedMediaRoutes { nodes, buses, reply } => {
                // A deck can finish during a UI edit. Never reserve links for an exited client.
                let _ = reply.send(self.set_media_routes(nodes, buses, true));
            }
            EngineCommand::EditStrip { edit, reply } => {
                let _ = reply.send(self.edit_strip(edit));
            }
            EngineCommand::SetGain { target, db } => {
                match target {
                    Target::Strip { strip } => {
                        if let Some(s) = self.app.strips.iter_mut().find(|s| s.id == strip) {
                            s.gain_db = db;
                        }
                    }
                    Target::Bus { bus } => {
                        if let Some(b) = self.app.buses.iter_mut().find(|b| b.id == bus) {
                            b.gain_db = db;
                        }
                    }
                }
                self.apply_gain(target);
                // No state event: gains stream at rAF rate and the frontend is
                // optimistic. Still mark dirty so the debounced save picks it up.
                self.dirty = true;
            }
            EngineCommand::SetMute { target, mute } => {
                match target {
                    Target::Strip { strip } => {
                        if let Some(s) = self.app.strips.iter_mut().find(|s| s.id == strip) {
                            s.mute = mute;
                        }
                        self.apply_strip_mutes();
                    }
                    Target::Bus { bus } => {
                        if let Some(b) = self.app.buses.iter_mut().find(|b| b.id == bus) {
                            b.mute = mute;
                        }
                        self.apply_bus_mute(bus);
                    }
                }
                self.send_state();
            }
            EngineCommand::SetSolo { strip, solo } => {
                if let Some(s) = self.app.strips.iter_mut().find(|s| s.id == strip) {
                    s.solo = solo;
                }
                self.apply_strip_mutes();
                self.send_state();
            }
            EngineCommand::SetRoute { strip, bus, on } => {
                let Some(target) = self.app.buses.iter().find(|b| b.id == bus) else { return };
                if let Some(source) = self.app.strips.iter_mut().find(|s| s.id == strip) {
                    source.routes.insert(bus, on);
                    self.links.set_route(&source.out_node(), &target.in_node(), on);
                    self.reconcile();
                    self.send_state();
                }
            }
            EngineCommand::SetGateParams { strip, params } => {
                if let Some(s) = self.app.strips.iter_mut().find(|s| s.id == strip) {
                    s.gate = params;
                }
                if let Some(s) = self.app.strips.iter().find(|s| s.id == strip) {
                    self.apply_gate(s);
                }
            }
            EngineCommand::SetCompParams { strip, params } => {
                if let Some(s) = self.app.strips.iter_mut().find(|s| s.id == strip) {
                    s.comp = params;
                }
                if let Some(s) = self.app.strips.iter().find(|s| s.id == strip) {
                    self.apply_comp(s);
                }
            }
            EngineCommand::SetEqParams { strip, params } => {
                tracing::debug!(
                    "SetEqParams strip={strip} enabled={} gains={:?}",
                    params.enabled,
                    params.bands.iter().map(|b| b.gain_db).collect::<Vec<_>>()
                );
                if let Some(s) = self.app.strips.iter_mut().find(|s| s.id == strip) {
                    s.eq = params;
                }
                if let Some(s) = self.app.strips.iter().find(|s| s.id == strip) {
                    self.apply_eq(s);
                }
                self.dirty = true;
            }
            EngineCommand::SetLimiterParams { bus, params } => {
                if let Some(b) = self.app.buses.iter_mut().find(|b| b.id == bus) {
                    b.limiter = params;
                }
                if let Some(b) = self.app.buses.iter().find(|b| b.id == bus) {
                    self.apply_limiter(b);
                }
            }
            EngineCommand::SetStripDevice { strip, hw_key } => {
                let known = self.model.node_by_name(&hw_key).is_some();
                if let Some(s) = self.app.strips.iter_mut().find(|s| s.id == strip) {
                    if s.kind != StripKind::Hardware {
                        return;
                    }
                    s.hw_key = Some(hw_key);
                    s.online = known;
                }
                self.reload_strip(strip);
                self.send_state();
            }
            EngineCommand::SetBusTarget { bus, hw_key } => {
                if bus.kind() != BusKind::Hardware || !self.is_physical_sink(&hw_key) {
                    self.send_state();
                    return;
                }
                let Some(index) = self.app.buses.iter().position(|b| b.id == bus) else { return };
                let mut updated = self.app.buses[index].clone();
                if updated.target_hw_key.as_deref() == Some(&hw_key) { return; }
                updated.target_hw_key = Some(hw_key);
                match self.make_bus_module(&updated) {
                    Ok(module) => {
                        self.nodes.remove(&updated.in_node());
                        self.wanted_controls.insert(updated.in_node());
                        self.bus_modules.insert(bus, module);
                        self.app.buses[index] = updated;
                        self.reconcile();
                        self.send_state();
                    }
                    Err(e) => {
                        tracing::warn!("{e}");
                        self.send_state();
                    }
                }
            }
            EngineCommand::SetDefaultOutput { on } => {
                self.apply_default_output(on);
                self.send_state();
            }
            EngineCommand::SetMetersEnabled { on } => {
                // The taps keep accumulating while disabled — peak is a latched
                // max — so discard whatever piled up rather than opening with a
                // stale spike from minutes ago.
                if on && !self.meters_on {
                    self.meter_frame();
                }
                self.meters_on = on;
            }
            EngineCommand::Shutdown => unreachable!("handled by caller"),
        }
    }

    fn apply_default_output(&mut self, on: bool) {
        let Some((md, _)) = &self.metadata else {
            tracing::warn!("no default metadata bound; cannot set default output");
            return;
        };
        if on {
            let Some(system) = strip_edit::default_strip(&self.app.strips).map(StripState::node_base)
            else {
                return;
            };
            md.set_property(
                0,
                "default.configured.audio.sink",
                Some("Spa:String:JSON"),
                Some(&format!("{{\"name\":\"{system}\"}}")),
            );
            tracing::info!("default output -> {system}");
        } else {
            // Restore the remembered hardware default, or clear so the
            // session manager picks the best available device.
            match &self.default_sink {
                Some(hw) => md.set_property(
                    0,
                    "default.configured.audio.sink",
                    Some("Spa:String:JSON"),
                    Some(&format!("{{\"name\":\"{hw}\"}}")),
                ),
                None => md.set_property(0, "default.configured.audio.sink", None, None),
            }
            tracing::info!("default output restored to {:?}", self.default_sink);
        }
        self.app.take_default_output = on;
    }

    // ---- metering -----------------------------------------------------------

    fn meter_frame(&mut self) -> lm_protocol::MeterFrame {
        self.seq = self.seq.wrapping_add(1);
        lm_protocol::MeterFrame {
            seq: self.seq,
            strips: self.app.strips.iter().map(|s| meter_level(self.strip_taps.get(&s.id))).collect(),
            buses: self.app.buses.iter().map(|b| meter_level(self.bus_taps.get(&b.id))).collect(),
        }
    }
}

fn meter_level(tap: Option<&MeterTap>) -> [f32; 4] {
    tap.map_or([crate::meter::SILENT_DB; 4], |t| t.accum.drain())
}

fn routes(on: &[BusId]) -> std::collections::BTreeMap<BusId, bool> {
    BusId::DEFAULTS.iter().map(|b| (*b, on.contains(b))).collect()
}

fn bus(id: BusId, label: &str, target: Option<String>) -> BusState {
    BusState {
        id,
        label: label.into(),
        target_hw_key: target,
        online: true,
        gain_db: 0.0,
        mute: false,
        limiter: LimiterParams::default(),
    }
}

fn run(
    cmd_rx: pipewire::channel::Receiver<EngineCommand>,
    evt_tx: mpsc::Sender<EngineEvent>,
) -> Result<(), Box<dyn std::error::Error>> {
    pipewire::init();
    let mainloop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let registry = core.get_registry_rc()?;

    let engine = Rc::new(RefCell::new(Engine {
        context: context.clone(),
        core: core.clone(),
        evt_tx,
        app: AppState::default(),
        model: GraphModel::default(),
        links: LinkManager::default(),
        media_routes: MediaRoutes::default(),
        last_bus_numbers: BTreeMap::new(),
        strip_modules: HashMap::new(),
        bus_modules: HashMap::new(),
        last_strip_id: 0,
        strip_taps: HashMap::new(),
        bus_taps: HashMap::new(),
        nodes: HashMap::new(),
        wanted_controls: HashSet::new(),
        metadata: None,
        default_sink: None,
        default_source: None,
        built: false,
        dirty: false,
        seq: 0,
        meters_on: true,
    }));

    // --- registry events -> model + binding + reconcile ---
    let _reg_listener = {
        let engine = engine.clone();
        let engine_rm = engine.clone();
        let registry_weak = registry.downgrade();
        registry
            .add_listener_local()
            .global(move |global| {
                let mut e = engine.borrow_mut();
                match global.type_ {
                    ObjectType::Node => {
                        let Some(props) = global.props else { return };
                        let Some(n) = parse::node(global.id, props) else { return };
                        let name = n.name.clone();
                        let is_device = n.media_class == "Audio/Sink" || n.media_class == "Audio/Source";
                        if e.media_routes.wrong_stream_class(&name, &n.media_class) {
                            let Engine { media_routes, links, .. } = &mut *e;
                            media_routes.disconnected(&name, links);
                        }
                        e.model.nodes.insert(global.id, n);
                        if e.wanted_controls.contains(&name) && e.model.node_by_name(&name).is_some_and(|n| n.id == global.id) {
                            if let Some(registry) = registry_weak.upgrade() {
                                if let Ok(node) = registry.bind::<Node, _>(global) {
                                    e.nodes.insert(name.clone(), (global.id, node));
                                    e.apply_all_for(&name);
                                }
                            }
                        }
                        // Hardware strip target reappeared -> back online.
                        let mut changed = false;
                        for s in &mut e.app.strips {
                            if s.hw_key.as_deref() == Some(name.as_str()) && !s.online {
                                s.online = true;
                                changed = true;
                            }
                        }
                        if e.built && (is_device || changed) {
                            e.send_state();
                        }
                    }
                    ObjectType::Port => {
                        let Some(props) = global.props else { return };
                        if let Some(p) = parse::port(global.id, props) {
                            e.model.ports.insert(global.id, p);
                            if e.built {
                                e.reconcile();
                            }
                        }
                    }
                    ObjectType::Link => {
                        let Some(props) = global.props else { return };
                        if let Some(l) = parse::link(global.id, props) {
                            let media_link = [l.output_node, l.input_node].iter()
                                .filter_map(|id| e.model.nodes.get(id))
                                .any(|n| n.name.starts_with("lm.media."));
                            if media_link {
                                if let Some(registry) = registry_weak.upgrade() {
                                    if let Ok(link) = registry.bind::<pipewire::link::Link, _>(global) {
                                        e.media_routes.observe_link(l.id, link);
                                    }
                                }
                            }
                            e.model.links.insert(global.id, l);
                        }
                    }
                    ObjectType::Metadata => {
                        let Some(props) = global.props else { return };
                        if props.get("metadata.name") != Some("default") || e.metadata.is_some() {
                            return;
                        }
                        let Some(registry) = registry_weak.upgrade() else { return };
                        if let Ok(md) = registry.bind::<Metadata, _>(global) {
                            let engine2 = engine.clone();
                            let listener = md
                                .add_listener_local()
                                .property(move |_subject, key, _type, value| {
                                    let mut e = engine2.borrow_mut();
                                    let name = value.and_then(parse_default_name);
                                    // Ignore our own nodes: while we ARE the
                                    // default, keep remembering the hardware
                                    // device underneath (A1 target, restore).
                                    if name.as_deref().is_some_and(|n| n.starts_with("lm.")) {
                                        return 0;
                                    }
                                    match key {
                                        Some("default.audio.sink") => e.default_sink = name,
                                        Some("default.audio.source") => e.default_source = name,
                                        _ => {}
                                    }
                                    0
                                })
                                .register();
                            e.metadata = Some((md, Box::new(listener)));
                        }
                    }
                    _ => {}
                }
            })
            .global_remove(move |id| {
                let mut e = engine_rm.borrow_mut();
                let removed_name = e.model.nodes.get(&id).map(|n| n.name.clone());
                let removed_media_link = e.media_routes.remove_link(id);
                e.model.remove_global(id);
                {
                    let Engine { links, model, .. } = &mut *e;
                    links.prune_dead(model);
                }
                if removed_media_link {
                    // A quick reselect can still see the old link global and defer its replacement.
                    e.reconcile();
                }
                if let Some(name) = removed_name {
                    if e.model.node_by_name(&name).is_none() {
                        let Engine { media_routes, links, .. } = &mut *e;
                        media_routes.disconnected(&name, links);
                    }
                    // Drop stale proxies so the node re-binds if it reappears
                    // (device replug, strip/bus module reload).
                    if e.nodes.get(&name).is_some_and(|(bound, _)| *bound == id) {
                        e.nodes.remove(&name);
                    }
                    let mut changed = false;
                    for s in &mut e.app.strips {
                        if s.hw_key.as_deref() == Some(name.as_str()) {
                            s.online = false;
                            changed = true;
                        }
                    }
                    if e.built {
                        if changed {
                            tracing::info!("device {name} disappeared");
                        }
                        e.send_state();
                    }
                }
            })
            .register()
    };

    // --- initial enumeration done -> build graph ---
    let _core_listener = {
        let engine = engine.clone();
        core.add_listener_local()
            .done(move |_id, _seq| {
                engine.borrow_mut().build_graph();
            })
            .register()
    };
    core.sync(0)?;

    // --- commands from the Tauri side ---
    let _attached = {
        let engine = engine.clone();
        let ml = mainloop.clone();
        cmd_rx.attach(mainloop.loop_(), move |cmd| {
            if matches!(cmd, EngineCommand::Shutdown) {
                engine.borrow_mut().save_now();
                ml.quit();
                return;
            }
            engine.borrow_mut().handle(cmd);
        })
    };

    // --- 30 Hz meter drain ---
    let timer = {
        let engine = engine.clone();
        mainloop.loop_().add_timer(move |_| {
            let mut e = engine.borrow_mut();
            if !e.built || !e.meters_on {
                return;
            }
            let frame = e.meter_frame();
            let _ = e.evt_tx.send(EngineEvent::Meters(frame));
        })
    };
    timer
        .update_timer(Some(Duration::from_millis(33)), Some(Duration::from_millis(33)))
        .into_result()?;

    // Debounced profile auto-save.
    let save_timer = {
        let engine = engine.clone();
        mainloop.loop_().add_timer(move |_| {
            let mut e = engine.borrow_mut();
            if e.built && e.dirty {
                e.save_now();
            }
        })
    };
    save_timer
        .update_timer(Some(Duration::from_secs(5)), Some(Duration::from_secs(5)))
        .into_result()?;

    tracing::info!("engine running");
    mainloop.run();
    tracing::info!("engine stopped");
    Ok(())
}

/// Metadata values look like `{"name":"alsa_output.foo"}`.
fn parse_default_name(value: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(value)
        .ok()?
        .get("name")?
        .as_str()
        .map(String::from)
}
