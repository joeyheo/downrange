//! Editing a system definition: every change the diagram editor can make, as plain functions on
//! plain data, with undo. No drawing here, so each operation is under test.
//!
//! An edit either leaves a definition that validates, or is refused with the reason and changes
//! nothing. Positions are kept beside the definition, not in it: they belong to a diagram.

use std::collections::BTreeMap;

use downrange_core::system::{Component, ComponentType, Connection, ConnectionKind, Measurement, Medium, Port, SystemDef, ValueKind};

pub const GRID: f32 = 2.0;
const UNDO_KEPT: usize = 200;

/// Where each component sits on one diagram, in diagram units.
pub type Places = BTreeMap<String, [f32; 2]>;

#[derive(Clone, PartialEq)]
struct Snapshot {
    def: SystemDef,
    places: Places,
}

pub struct Editor {
    pub def: SystemDef,
    pub places: Places,
    pub selected: Vec<String>,
    /// A port picked as the start of a connection: "component.port".
    pub pending: Option<String>,
    /// Why the last edit was refused.
    pub refused: Option<String>,
    /// True when there are changes that have not been written to the file.
    pub dirty: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

/// The ports a new component of each type starts with.
pub fn default_ports(ty: ComponentType) -> Vec<Port> {
    let p = |id: &str, medium| Port { id: id.into(), medium };
    match ty {
        ComponentType::Tank => vec![p("out", Medium::Liquid), p("ret", Medium::Liquid)],
        ComponentType::Pump => vec![p("in", Medium::Liquid), p("out", Medium::Liquid), p("shaft", Medium::Mechanical)],
        ComponentType::Valve | ComponentType::Sensor | ComponentType::Pipe => vec![p("in", Medium::Liquid), p("out", Medium::Liquid)],
        ComponentType::Source => vec![p("out", Medium::Electrical)],
        ComponentType::Motor => vec![p("supply", Medium::Electrical), p("shaft", Medium::Mechanical)],
        ComponentType::Controller => vec![p("in", Medium::Signal), p("drive", Medium::Signal)],
        ComponentType::Processor => vec![p("in", Medium::Signal), p("out", Medium::Signal)],
        ComponentType::Subsystem => Vec::new(),
    }
}

pub fn snap(v: f32) -> f32 {
    (v / GRID).round() * GRID
}

/// Places for components that have none yet: a grid, left to right, in definition order.
pub fn auto_place(def: &SystemDef, places: &mut Places) {
    let per_row = (def.components.len() as f32).sqrt().ceil().max(1.0) as usize;
    let mut k = 0;
    for c in &def.components {
        if !places.contains_key(&c.id) {
            // Skip cells something already sits near.
            loop {
                let at = [10.0 + (k % per_row) as f32 * 24.0, 10.0 + (k / per_row) as f32 * 18.0];
                k += 1;
                if !places.values().any(|p| (p[0] - at[0]).abs() < 12.0 && (p[1] - at[1]).abs() < 9.0) {
                    places.insert(c.id.clone(), at);
                    break;
                }
            }
        }
    }
    places.retain(|id, _| def.component(id).is_some());
}

impl Editor {
    pub fn new(def: SystemDef, mut places: Places) -> Editor {
        auto_place(&def, &mut places);
        Editor {
            def,
            places,
            selected: Vec::new(),
            pending: None,
            refused: None,
            dirty: false,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Apply a change. If the result does not validate, put everything back and say why.
    fn edit(&mut self, change: impl FnOnce(&mut SystemDef, &mut Places)) -> bool {
        let before = Snapshot {
            def: self.def.clone(),
            places: self.places.clone(),
        };
        change(&mut self.def, &mut self.places);
        if let Err(e) = self.def.validate() {
            self.def = before.def;
            self.places = before.places;
            self.refused = Some(e.message);
            return false;
        }
        auto_place(&self.def, &mut self.places);
        let after = Snapshot {
            def: self.def.clone(),
            places: self.places.clone(),
        };
        if after != before {
            self.undo.push(before);
            if self.undo.len() > UNDO_KEPT {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.dirty = true;
        }
        self.refused = None;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn swap(&mut self, from_undo: bool) -> bool {
        let Some(s) = (if from_undo { self.undo.pop() } else { self.redo.pop() }) else {
            return false;
        };
        let now = Snapshot {
            def: std::mem::replace(&mut self.def, s.def),
            places: std::mem::replace(&mut self.places, s.places),
        };
        if from_undo {
            self.redo.push(now);
        } else {
            self.undo.push(now);
        }
        self.selected.retain(|id| self.def.component(id).is_some());
        self.pending = None;
        self.refused = None;
        self.dirty = true;
        true
    }
    pub fn undo(&mut self) -> bool {
        self.swap(true)
    }
    pub fn redo(&mut self) -> bool {
        self.swap(false)
    }

    /// An id not used by anything yet: "pump-1", "pump-2", ...
    fn fresh_id(&self, stem: &str) -> String {
        let used = |id: &str| {
            self.def.components.iter().any(|c| c.id == id)
                || self.def.connections.iter().any(|c| c.id == id)
                || self.def.checks.iter().any(|c| c.id == id)
                || self.def.requirements.iter().any(|c| c.id == id)
        };
        (1..).map(|n| format!("{stem}-{n}")).find(|id| !used(id)).expect("some number is free")
    }

    /// Add a component of `ty` at a position. Returns its id.
    pub fn add(&mut self, ty: ComponentType, at: [f32; 2]) -> Option<String> {
        let id = self.fresh_id(&format!("{ty:?}").to_lowercase());
        let new = Component {
            id: id.clone(),
            ty,
            name: String::new(),
            parent: None,
            description: String::new(),
            provenance: String::new(),
            params: BTreeMap::new(),
            ports: default_ports(ty),
            measurements: Vec::new(),
        };
        let place = [snap(at[0]), snap(at[1])];
        let key = id.clone();
        self.edit(move |def, places| {
            def.components.push(new);
            places.insert(key, place);
        })
        .then(|| {
            self.selected = vec![id.clone()];
            id
        })
    }

    /// Move the selected components by a distance, snapped to the grid.
    pub fn move_selected(&mut self, by: [f32; 2]) -> bool {
        let ids = self.selected.clone();
        let step = [snap(by[0]), snap(by[1])];
        if step == [0.0, 0.0] || ids.is_empty() {
            return false;
        }
        self.edit(|_, places| {
            for id in &ids {
                if let Some(p) = places.get_mut(id) {
                    *p = [(p[0] + step[0]).clamp(0.0, 2000.0), (p[1] + step[1]).clamp(0.0, 2000.0)];
                }
            }
        })
    }

    /// Delete the selected components, with their connections. Checks and requirements that
    /// name one of them stop the deletion: they would be left pointing at nothing.
    pub fn delete_selected(&mut self) -> bool {
        let ids = self.selected.clone();
        if ids.is_empty() {
            return false;
        }
        let ok = self.edit(|def, places| {
            let gone = |end: &str| {
                ids.iter()
                    .any(|id| end == id || end.strip_prefix(id.as_str()).is_some_and(|r| r.starts_with('.')))
            };
            def.connections.retain(|k| !gone(&k.from) && !gone(&k.to));
            def.components.retain(|c| !ids.contains(&c.id));
            for id in &ids {
                places.remove(id);
            }
        });
        if ok {
            self.selected.clear();
            self.pending = None;
        }
        ok
    }

    /// Copy the selected components, with their ports, parameters and type. Bindings are not
    /// copied: two components reading the same channel is almost never what is meant.
    pub fn duplicate_selected(&mut self) -> bool {
        let ids = self.selected.clone();
        let mut made = Vec::new();
        for id in ids {
            let Some(src) = self.def.component(&id).cloned() else { continue };
            let new_id = self.fresh_id(&format!("{:?}", src.ty).to_lowercase());
            let at = self.places.get(&id).copied().unwrap_or([10.0, 10.0]);
            let copy = Component {
                id: new_id.clone(),
                measurements: Vec::new(),
                ..src
            };
            let key = new_id.clone();
            if self.edit(move |def, places| {
                def.components.push(copy);
                places.insert(key, [at[0] + 2.0 * GRID, at[1] + 2.0 * GRID]);
            }) {
                made.push(new_id);
            }
        }
        let any = !made.is_empty();
        if any {
            self.selected = made;
        }
        any
    }

    /// Click on a port. The first click remembers it. The second connects the two, if a
    /// connection between them is valid. The kind follows from the ports' media.
    pub fn click_port(&mut self, end: &str) -> bool {
        let Some(from) = self.pending.take() else {
            self.pending = Some(end.to_string());
            self.refused = None;
            return false;
        };
        if from == end {
            return false;
        }
        let medium = |e: &str| self.def.endpoint(e).and_then(|x| x.1).map(|p| p.medium);
        let kind = match (medium(&from), medium(end)) {
            (Some(Medium::Liquid), _) | (Some(Medium::Gas), _) => ConnectionKind::Material,
            (Some(Medium::Electrical), _) => ConnectionKind::Electrical,
            (Some(Medium::Signal), _) => ConnectionKind::Signal,
            (Some(Medium::Mechanical), _) => ConnectionKind::Mechanical,
            _ => ConnectionKind::Logical,
        };
        if self
            .def
            .connections
            .iter()
            .any(|k| (k.from == from && k.to == end) || (k.from == end && k.to == from))
        {
            self.refused = Some(format!("{from} and {end} are already connected"));
            return false;
        }
        let new = Connection {
            id: self.fresh_id("link"),
            kind,
            from,
            to: end.to_string(),
        };
        self.edit(|def, _| def.connections.push(new))
    }

    pub fn disconnect(&mut self, connection_id: &str) -> bool {
        let id = connection_id.to_string();
        self.edit(|def, _| def.connections.retain(|k| k.id != id))
    }

    /// Bind a channel to a role on a component, replacing what that role had. An empty channel unbinds it.
    pub fn bind(&mut self, component: &str, role: &str, channel: &str, unit: &str) -> bool {
        let (component, role, channel, unit) = (
            component.to_string(),
            role.trim().to_string(),
            channel.trim().to_string(),
            unit.trim().to_string(),
        );
        if role.is_empty() {
            self.refused = Some("a binding needs a role: what the value is to the component".into());
            return false;
        }
        self.edit(|def, _| {
            if let Some(c) = def.components.iter_mut().find(|c| c.id == component) {
                c.measurements.retain(|m| m.role != role);
                if !channel.is_empty() {
                    c.measurements.push(Measurement {
                        role,
                        channel,
                        unit,
                        kind: ValueKind::Measured,
                    });
                }
            }
        })
    }

    pub fn rename(&mut self, component: &str, name: &str) -> bool {
        let (component, name) = (component.to_string(), name.to_string());
        self.edit(|def, _| {
            if let Some(c) = def.components.iter_mut().find(|c| c.id == component) {
                c.name = name;
            }
        })
    }

    /// Components whose id, name, type or bound channels contain `text`. Empty text matches all.
    pub fn matches(&self, text: &str) -> Vec<String> {
        let t = text.trim().to_lowercase();
        self.def
            .components
            .iter()
            .filter(|c| {
                t.is_empty()
                    || c.id.to_lowercase().contains(&t)
                    || c.name.to_lowercase().contains(&t)
                    || format!("{:?}", c.ty).to_lowercase().contains(&t)
                    || c.measurements.iter().any(|m| m.channel.to_lowercase().contains(&t))
            })
            .map(|c| c.id.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        let def = SystemDef::from_toml("[system]\nid = \"t\"\n").unwrap();
        Editor::new(def, Places::new())
    }

    #[test]
    fn add_connect_bind_and_every_step_undoes_and_redoes() {
        let mut e = editor();
        let pump = e.add(ComponentType::Pump, [11.3, 9.1]).unwrap();
        let tank = e.add(ComponentType::Tank, [40.0, 10.0]).unwrap();
        assert_eq!((pump.as_str(), tank.as_str()), ("pump-1", "tank-1"));
        assert_eq!(e.places[&pump], [12.0, 10.0], "snapped to the grid");
        // First click picks a port, second connects.
        assert!(!e.click_port("tank-1.out"));
        assert!(e.click_port("pump-1.in"));
        assert_eq!(e.def.connections[0].kind, ConnectionKind::Material);
        assert!(e.bind(&pump, "speed", "loop.pump_speed", "rpm"));
        assert!(e.rename(&pump, "Main pump"));
        let full = e.def.clone();
        assert!(e.dirty);

        // Four undos walk back through rename, bind, connect and the tank.
        for _ in 0..4 {
            assert!(e.undo());
        }
        assert_eq!((e.def.components.len(), e.def.connections.len()), (1, 0));
        assert!(e.def.components[0].measurements.is_empty() && e.def.components[0].name.is_empty());
        for _ in 0..4 {
            assert!(e.redo());
        }
        assert_eq!(e.def, full);
        assert!(!e.redo(), "nothing left to redo");
        // A new edit after an undo forgets the redo history.
        e.undo();
        e.add(ComponentType::Valve, [0.0, 0.0]);
        assert!(!e.can_redo());
        // What the editor built is a definition that validates and survives a save.
        assert_eq!(SystemDef::from_toml(&e.def.to_toml()).unwrap().components.len(), e.def.components.len());
    }

    #[test]
    fn invalid_edits_are_refused_and_change_nothing() {
        let mut e = editor();
        e.add(ComponentType::Pump, [10.0, 10.0]);
        e.add(ComponentType::Motor, [40.0, 10.0]);
        let before = e.def.clone();
        // A liquid port to an electrical port.
        e.click_port("pump-1.out");
        assert!(!e.click_port("motor-1.supply"));
        assert!(e.refused.as_deref().unwrap().contains("cannot join"), "{:?}", e.refused);
        assert_eq!(e.def, before);
        assert!(!e.can_undo() || e.def == before);
        // The shafts do connect, once.
        e.click_port("motor-1.shaft");
        assert!(e.click_port("pump-1.shaft"));
        e.click_port("pump-1.shaft");
        assert!(!e.click_port("motor-1.shaft"));
        assert!(e.refused.as_deref().unwrap().contains("already connected"));
        // A port that does not exist.
        e.click_port("pump-1.out");
        assert!(!e.click_port("pump-1.nowhere"));
        assert!(!e.bind("pump-1", " ", "x", ""), "a binding needs a role");
    }

    #[test]
    fn delete_takes_connections_with_it_and_duplicate_does_not_copy_bindings() {
        let mut e = editor();
        e.add(ComponentType::Pump, [10.0, 10.0]);
        e.add(ComponentType::Valve, [40.0, 10.0]);
        e.click_port("pump-1.out");
        e.click_port("valve-1.in");
        e.bind("valve-1", "position", "v.pos", "%");
        e.selected = vec!["valve-1".into()];
        assert!(e.duplicate_selected());
        assert_eq!(e.selected, vec!["valve-2".to_string()]);
        let copy = e.def.component("valve-2").unwrap();
        assert!(copy.measurements.is_empty() && copy.ports.len() == 2);
        assert_ne!(e.places["valve-2"], e.places["valve-1"]);
        e.selected = vec!["valve-1".into()];
        assert!(e.delete_selected());
        assert!(e.def.connections.is_empty() && e.def.component("valve-1").is_none() && !e.places.contains_key("valve-1"));
        assert!(e.undo());
        assert_eq!(e.def.connections.len(), 1);
        // Moving: snapped, undoable, and a move of nothing is not an edit.
        e.selected = vec!["pump-1".into()];
        let depth = e.undo.len();
        assert!(!e.move_selected([0.4, 0.3]));
        assert!(e.move_selected([5.1, -2.9]));
        assert_eq!(e.places["pump-1"], [16.0, 8.0]);
        assert_eq!(e.undo.len(), depth + 1);
        assert_eq!(e.matches("valve"), vec!["valve-1".to_string(), "valve-2".to_string()]);
        assert_eq!(e.matches("v.pos"), vec!["valve-1".to_string()]);
        assert_eq!(e.matches("").len(), 3);
    }

    #[test]
    fn deleting_a_component_a_check_depends_on_is_refused() {
        let text = include_str!("../../../systems/demo-loop.system.toml");
        let mut e = Editor::new(SystemDef::from_toml(text).unwrap(), Places::new());
        assert_eq!(e.places.len(), e.def.components.len(), "every component got a place");
        e.selected = vec!["P1".into()];
        assert!(!e.delete_selected());
        assert!(e.refused.as_deref().unwrap().contains("P1"), "{:?}", e.refused);
        assert!(e.def.component("P1").is_some());
    }
}
