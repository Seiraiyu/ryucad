//! What ryueda's inputs look like (ryueda 15.C, design 1366 phase 8):
//! each request's params as JSON Schema 2020-12, each JSON-valued flag's
//! schema and example, and which command sends which method.

pub mod answer;
pub mod foreign;

use crate::error::Result;
use schemars::Schema;
use serde_json::Value;
use std::sync::LazyLock;

/// A JSON-valued flag: the command's words, the flag's long name, the
/// param it fills (its pointer) and its schema with one example, which
/// the help and `ryueda schema` both give.
pub struct Flag {
    pub command: &'static str,
    pub long: &'static str,
    pub at: &'static str,
    pub schema: fn() -> Schema,
    pub example: fn() -> Value,
    pub check: fn(Value) -> Result<()>,
}

/// A schema for `T`, its definitions inline under `$defs`.
pub fn schema_of<T: schemars::JsonSchema>() -> Schema {
    schemars::generate::SchemaSettings::draft2020_12()
        .into_generator()
        .into_root_schema_for::<T>()
}

/// Whether `v` reads as a `T`.
pub fn check_of<T: serde::de::DeserializeOwned>(v: Value) -> Result<()> {
    crate::input::read::<T>(v, "").map(drop)
}

/// One [`Flag`]: `flag!("symbol edit", "ops", "/ops", Ops<SymbolOp>, [{"op": …}])`.
#[macro_export]
macro_rules! flag {
    ($command:literal, $long:literal, $at:literal, $ty:ty, $example:tt) => {
        $crate::schema::Flag {
            command: $command,
            long: $long,
            at: $at,
            schema: $crate::schema::schema_of::<$ty>,
            example: || serde_json::json!($example),
            check: $crate::schema::check_of::<$ty>,
        }
    };
}

/// Every JSON-valued flag, one entry each; the typing tasks add theirs.
pub const FLAGS: &[Flag] = &[
    flag!(
        "libcomp create",
        "footprints",
        "/footprints",
        Vec<crate::libcmd::FootprintArg>,
        [
            {"footprint": "sot23", "pins": {"1": ["3"]}},
            {"footprint": "lib/passives/footprint/r_0402"}
        ]
    ),
    flag!(
        "libcomp edit",
        "footprints",
        "/footprints",
        Vec<crate::libcmd::FootprintArg>,
        [
            {"footprint": "sot23", "pins": {"1": ["3"]}},
            {"footprint": "lib/passives/footprint/r_0402"}
        ]
    ),
    flag!(
        "footprint create",
        "ops",
        "/ops",
        crate::input::Ops<crate::fpedit::FootprintOp>,
        [
            {"op": "add", "pad": null, "number": "1", "kind": "smd", "shape": "rect",
             "at": [0, 0], "size": ["1 mm", "1 mm"], "layers": ["copper.top", "mask.top"]},
            {"op": "add", "graphic": null, "type": "rect", "layer": "courtyard.top",
             "start": ["-1", "1"], "end": ["1", "-1"], "width": "0.05"},
            {"op": "add", "field": "reference", "layer": "silk.top",
             "at": [0, "1.5"], "size": ["1", "1"]}
        ]
    ),
    flag!(
        "footprint edit",
        "ops",
        "/ops",
        crate::input::Ops<crate::fpedit::FootprintOp>,
        [
            {"op": "set", "pad": "p1", "size": ["0.6", "0.7"]},
            {"op": "move", "pad": "p2", "by": ["0.1", 0]},
            {"op": "add", "pad": null, "number": "3", "kind": "npth", "shape": "circle",
             "at": [0, "2"], "size": ["3", "3"], "drill": {"shape": "round", "diameter": "3"},
             "layers": ["copper.all"]}
        ]
    ),
    flag!(
        "symbol create",
        "pins",
        "/pins",
        Vec<crate::template::PinSpec>,
        [
            {"number": "1", "name": "VDD", "type": "power_in"},
            {"number": "2", "name": "GND", "type": "power_in"},
            {"number": "3", "name": "IN", "type": "input"}
        ]
    ),
    flag!(
        "symbol create",
        "ops",
        "/ops",
        crate::input::Ops<crate::edit::SymbolOp>,
        [
            {"op": "add", "pin": "1", "type": "passive", "at": ["0", "3.81 mm"], "side": "up", "length": "1.27 mm"},
            {"op": "add", "graphic": "rect", "start": ["-1.016 mm", "2.54 mm"], "end": ["1.016 mm", "-2.54 mm"]}
        ]
    ),
    flag!(
        "symbol edit",
        "ops",
        "/ops",
        crate::input::Ops<crate::edit::SymbolOp>,
        [
            {"op": "set", "pin": "1", "name": "A", "unit": null},
            {"op": "move", "graphic": "g1", "by": ["0.1 mm", 0]}
        ]
    ),
    flag!(
        "sim create",
        "ops",
        "/ops",
        crate::input::Ops<crate::sim::ops::SimOp>,
        [
            {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"],
             "wave": {"pulse": ["0", "5 V", "0", "1 ns", "1 ns", "1 s", "2 s"]}},
            {"op": "add", "load": "cl", "kind": "c", "at": ["out", "rail:gnd"], "value": "1 nF"},
            {"op": "add", "analysis": "tran", "kind": "tran", "stop": "50 us", "max_step": "100 ns"},
            {"op": "add", "probe": "out", "net": "out"},
            {"op": "add", "measure": "final", "of": "out", "what": "value_at", "analysis": "tran",
             "at": "50 us", "unit": "V", "limits": {"min": 2.45, "max": 2.55}}
        ]
    ),
    flag!(
        "sim edit",
        "ops",
        "/ops",
        crate::input::Ops<crate::sim::ops::SimOp>,
        [
            {"op": "set", "measure": "final", "limits": {"max": 2.6}},
            {"op": "set", "analysis": "tran", "stop": "100 us"},
            {"op": "remove", "load": "cl"}
        ]
    ),
    flag!(
        "board hole add",
        "ops",
        "/ops",
        crate::input::Ops<crate::board::asks::HoleAsk>,
        [{"at": ["5mm", "5mm"], "drill": "3.2mm", "id": "m1"}]
    ),
    flag!(
        "board via add",
        "ops",
        "/ops",
        crate::input::Ops<crate::board::asks::ViaAsk>,
        [
            {"net": "rail:gnd", "at": ["4.85mm", "2mm"], "id": "g1"},
            {"net": "sda", "at": "U1/5", "from": "top", "to": "in1",
             "diameter_on": {"in1": "0.45mm"}, "unused": "remove_keep_ends"}
        ]
    ),
    flag!(
        "board track add",
        "ops",
        "/ops",
        crate::input::Ops<crate::board::asks::TrackAsk>,
        [
            {"net": "sda", "layer": "top", "width": "0.25mm",
             "path": ["U1/1", ["12.4mm", "10.9mm"], "C7/1"], "id": "t1"},
            {"net": "sda", "layer": "bottom", "path": {"start": ["1mm", "1mm"], "edges": [
                {"type": "arc", "mid": ["2mm", "2mm"], "to": ["3mm", "1mm"]}]}}
        ]
    ),
    flag!(
        "board track edit",
        "ops",
        "/ops",
        crate::input::One<crate::board::asks::TrackEdit>,
        {"width": "0.3mm", "path": [["-1mm", "2mm"], "R1/1"]}
    ),
    flag!(
        "board place",
        "ops",
        "/ops",
        crate::input::Ops<crate::board::asks::PlaceAsk>,
        [{"ref": "U1", "at": ["14mm", "9mm"], "rotation": "90"},
         {"ref": "C7", "constraints": [{"near": "U1/1", "within": "3mm"}],
          "fields": {"reference": {"at": ["0mm", "-1.5mm"], "rotation": "270"}}}]
    ),
    flag!(
        "board route",
        "ops",
        "/ops",
        crate::input::One<crate::board::asks::RouteAsk>,
        {"net": "sda", "from": "R1/2", "to": "U1/5", "layer": "top",
         "steps": [{"through": ["12mm", "8mm"]}, {"via": ["14mm", "8mm"], "to_layer": "bottom"}],
         "width": "0.2mm"}
    ),
    flag!(
        "board pair",
        "ops",
        "/ops",
        crate::input::One<crate::board::asks::PairAsk>,
        {"from": "J2", "to": "U1", "layer": "top",
         "steps": [{"through": ["10mm", "5mm"]}], "corners": "arc"}
    ),
    flag!(
        "board lanes",
        "ops",
        "/ops",
        crate::input::One<crate::board::asks::LanesAsk>,
        {"nets": [{"net": "sda", "from": "U1/5", "to": "J1/3"}, {"net": "scl", "from": "U1/6", "to": "J1/4"}],
         "through": [["10mm", "5mm"], ["20mm", "5mm"]], "layer": "bottom"}
    ),
    flag!(
        "board create",
        "outline",
        "/outline",
        crate::board::asks::ContourAsk,
        {"start": ["0 mm", "0 mm"], "edges": [
            {"type": "line", "to": ["30 mm", "0 mm"]},
            {"type": "line", "to": ["30 mm", "20 mm"]},
            {"type": "arc", "mid": ["15 mm", "25 mm"], "to": ["0 mm", "20 mm"]},
            {"type": "line", "to": ["0 mm", "0 mm"]}]}
    ),
    flag!(
        "board edit",
        "outline",
        "/outline",
        crate::board::asks::ContourAsk,
        {"start": [0, 0], "edges": [
            {"type": "line", "to": ["30 mm", 0]},
            {"type": "line", "to": ["30 mm", "20 mm"]},
            {"type": "line", "to": [0, "20 mm"]},
            {"type": "line", "to": [0, 0]}]}
    ),
    flag!(
        "board edit",
        "cutouts",
        "/cutouts",
        Vec<crate::board::asks::ContourAsk>,
        [{"start": ["2 mm", "2 mm"], "edges": [
            {"type": "line", "to": ["4 mm", "2 mm"]},
            {"type": "line", "to": ["4 mm", "4 mm"]},
            {"type": "line", "to": ["2 mm", "2 mm"]}]}]
    ),
    flag!(
        "board edit",
        "stackup",
        "/stackup",
        crate::board::asks::StackupArg,
        {"layers": [
            {"kind": "copper", "thickness_nm": "35 um"},
            {"kind": "dielectric", "thickness_nm": "1.53 mm", "material": "FR-4", "er_ppm": 4400000},
            {"kind": "copper", "thickness_nm": "35 um"}]}
    ),
    flag!(
        "board stackup",
        "stackup",
        "/stackup",
        crate::board::asks::StackupArg,
        {"layers": [
            {"kind": "copper", "thickness_nm": "35 um"},
            {"kind": "dielectric", "thickness_nm": "1.53 mm", "material": "FR-4", "er_ppm": 4400000},
            {"kind": "copper", "thickness_nm": "35 um"}]}
    ),
    // A rule's fields, any of them: the flags fill the rest, and the
    // whole rule is judged as a rule (`rule_invalid` at its pointer).
    flag!(
        "lint rule add",
        "json",
        "/rule",
        serde_json::Map<String, serde_json::Value>,
        {"id": "dec_left", "what": "Decoupling left of its IC",
         "select": {"all": [{"kind": "component"}, {"idiom": "decoupling"}]},
         "require": {"position": {"of": {"name": "U3"}, "side": "left"}}}
    ),
    flag!(
        "lint rule edit",
        "json",
        "/rule",
        serde_json::Map<String, serde_json::Value>,
        {"severity": "error", "fix": null}
    ),
    flag!(
        "lint rule add",
        "require",
        "/require",
        crate::rulelang::require::Require,
        {"part_on_net": {"category": "capacitor", "to": "ground", "min": "100nF"}}
    ),
    flag!(
        "lint rule edit",
        "require",
        "/require",
        crate::rulelang::require::Require,
        {"naming": "active_low"}
    ),
    flag!(
        "board lint configure",
        "scope",
        "/scope",
        crate::query::Query,
        {"region": "power"}
    ),
    flag!(
        "board lint rule add",
        "json",
        "/rule",
        serde_json::Map<String, serde_json::Value>,
        {"id": "caps_level", "what": "Capacitors stand one way",
         "select": {"all": [{"kind": "part"}, {"part": "C*"}]},
         "require": {"rotation": [0, 180]}}
    ),
    flag!(
        "board lint rule edit",
        "json",
        "/rule",
        serde_json::Map<String, serde_json::Value>,
        {"severity": "error", "fix": null}
    ),
    flag!(
        "board lint rule add",
        "require",
        "/require",
        crate::rulelang::require::Require,
        {"board_edge": {"max": "2mm", "edge": "left"}}
    ),
    flag!(
        "board lint rule edit",
        "require",
        "/require",
        crate::rulelang::require::Require,
        {"on_side": "top"}
    ),
    flag!(
        "board keepout add",
        "contour",
        "/contour",
        crate::board::asks::ContourAsk,
        {"start": ["1 mm", "1 mm"], "edges": [
            {"type": "line", "to": ["3 mm", "1 mm"]},
            {"type": "line", "to": ["3 mm", "3 mm"]},
            {"type": "line", "to": ["1 mm", "1 mm"]}]}
    ),
    flag!(
        "board keepout add",
        "ops",
        "/ops",
        crate::input::Ops<crate::board::asks::KeepoutAsk>,
        [{"rect": ["0 mm", "0 mm", "2 mm", "2 mm"], "keep": ["vias", "tracks"], "id": "k1"},
         {"rect": ["7 mm", "7 mm", "9 mm", "9 mm"], "layer": ["top"], "keep": ["placements"]}]
    ),
    flag!(
        "board keepout edit",
        "contour",
        "/contour",
        crate::board::asks::ContourAsk,
        {"start": [0, 0], "edges": [
            {"type": "line", "to": ["2 mm", 0]},
            {"type": "arc", "mid": ["3 mm", "1 mm"], "to": ["2 mm", "2 mm"]},
            {"type": "line", "to": [0, 0]}]}
    ),
    flag!(
        "board room add",
        "contour",
        "/contour",
        crate::board::asks::ContourAsk,
        {"start": ["2 mm", "2 mm"], "edges": [
            {"type": "line", "to": ["12 mm", "2 mm"]},
            {"type": "line", "to": ["12 mm", "10 mm"]},
            {"type": "line", "to": ["2 mm", "2 mm"]}]}
    ),
    flag!(
        "board room edit",
        "contour",
        "/contour",
        crate::board::asks::ContourAsk,
        {"start": [0, 0], "edges": [
            {"type": "line", "to": ["8 mm", 0]},
            {"type": "line", "to": ["8 mm", "6 mm"]},
            {"type": "line", "to": [0, 0]}]}
    ),
    flag!(
        "board pour add",
        "contour",
        "/contour",
        crate::board::asks::ContourAsk,
        {"start": ["14 mm", "11 mm"], "edges": [
            {"type": "line", "to": ["22 mm", "11 mm"]},
            {"type": "line", "to": ["22 mm", "15 mm"]},
            {"type": "line", "to": ["14 mm", "15 mm"]},
            {"type": "line", "to": ["14 mm", "11 mm"]}]}
    ),
    flag!(
        "board pour add",
        "ops",
        "/ops",
        crate::input::Ops<crate::board::asks::PourAsk>,
        [{"net": "rail:gnd", "layer": "bottom", "whole": true, "id": "gnd"},
         {"net": "rail:v5v", "layer": "top", "rect": ["4 mm", "9 mm", "12 mm", "11 mm"],
          "priority": 2, "connect": "solid"}]
    ),
    flag!(
        "board pour edit",
        "contour",
        "/contour",
        crate::board::asks::ContourAsk,
        {"start": [0, 0], "edges": [
            {"type": "line", "to": ["10 mm", 0]},
            {"type": "line", "to": ["10 mm", "8 mm"]},
            {"type": "line", "to": [0, 0]}]}
    ),
    flag!(
        "board pour edit",
        "cutouts",
        "/cutouts",
        Vec<crate::board::asks::ContourAsk>,
        [{"start": ["26 mm", "7 mm"], "edges": [
            {"type": "line", "to": ["31.8 mm", "7 mm"]},
            {"type": "line", "to": ["31.8 mm", "8 mm"]},
            {"type": "line", "to": ["26 mm", "8 mm"]},
            {"type": "line", "to": ["26 mm", "7 mm"]}]}]
    ),
    flag!(
        "board drawing add",
        "ops",
        "/ops",
        crate::input::Ops<crate::board::asks::DrawingAsk>,
        [{"layer": "fab.top", "type": "line", "start": ["1 mm", "1 mm"], "end": ["3 mm", "1 mm"], "width_nm": "0.1 mm"},
         {"layer": "silk.top", "type": "text", "text": "REV A", "at": ["8 mm", "10 mm"], "rotation": "90",
          "size_nm": ["1 mm", "1 mm"], "thickness_nm": "0.15 mm", "id": "rev"}]
    ),
    flag!(
        "board drawing edit",
        "ops",
        "/ops",
        crate::input::One<crate::board::asks::DrawingEditAsk>,
        {"text": "REV B", "at": ["8 mm", "9 mm"]}
    ),
    flag!(
        "board si channel add",
        "band",
        "/band",
        crate::input::OrNone<crate::si::channel::Band>,
        {"to": "5 GHz", "points": 2001}
    ),
    flag!(
        "board si channel add",
        "limits",
        "/limits",
        crate::input::OrNone<crate::si::cmd::LimitsAsk>,
        {"impedance_tolerance_ppm": 100000,
         "return_loss": [{"to": "480 MHz", "db": "10"}],
         "insertion_loss": [{"to": "1 GHz", "db": "3"}]}
    ),
    flag!(
        "board si channel add",
        "drive",
        "/drive",
        crate::input::OrNone<crate::si::channel::Drive>,
        {"impedance": "25 ohm", "rise": "500 ps", "swing": "3.3 V"}
    ),
    flag!(
        "board si channel edit",
        "band",
        "/band",
        crate::input::OrNone<crate::si::channel::Band>,
        {"to": "20 GHz", "points": 2001}
    ),
    flag!(
        "board si channel edit",
        "limits",
        "/limits",
        crate::input::OrNone<crate::si::cmd::LimitsAsk>,
        {"insertion_loss": [{"to": "1 GHz", "db": "0.5"}]}
    ),
    flag!(
        "board si channel edit",
        "drive",
        "/drive",
        crate::input::OrNone<crate::si::channel::Drive>,
        {"impedance": "50 ohm", "rise": "1 ns", "swing": "1.8 V", "low": "0 V"}
    ),
    flag!(
        "board rules add",
        "scope",
        "/scope",
        crate::query::Query,
        {"all": [{"part": "U1"}, {"not": {"kind": "via"}}]}
    ),
    flag!("board rules add", "scope2", "/scope2", crate::query::Query, {"class": "power"}),
    flag!("board rules edit", "scope", "/scope", crate::query::Query, {"net": "GND"}),
    flag!(
        "board rules edit",
        "scope2",
        "/scope2",
        crate::query::Query,
        {"any": [{"footprint": "*0603*"}, {"side": "bottom"}]}
    ),
    flag!(
        "title-block put",
        "json",
        "/template",
        crate::title_block::Template,
        {"name": "Acme", "variants": {"first": {"size": [100000000, 20000000],
            "cells": [{"rect": [0, 0, 60000000, 20000000], "label": "TITLE", "text": "{title}", "size": 3500000}]}}}
    ),
    flag!(
        "comment add",
        "suggest",
        "/suggest",
        crate::comment::Suggested,
        {"method": "board.rules.set", "params": {"board": "main", "set": ["clearance=0.15mm"]}}
    ),
    flag!(
        "pdm configure",
        "property",
        "/properties",
        ryupdm::config::Declaration,
        {"type": "quantity", "dim": "length"}
    ),
    Flag {
        command: "pdm configure",
        long: "approvals",
        at: "/approvals",
        schema: crate::pdm::cmd::approvals_schema,
        example: || serde_json::json!({"rules": [{"count": 1, "from": ["alice", "bob"], "parts": ["*"]}]}),
        check: |v| {
            ryupdm::approvals::Approvals::from_json_in(&v, "/approvals", crate::pdm::NAME).map(drop)
        },
    },
    flag!(
        "standards set",
        "patch",
        "/patch",
        crate::standards::Patch,
        {"shapes": "iec", "classes": {"ic": {"max_pins_per_unit": 100}}}
    ),
    // `--value` keeps its own reader (`loose_json`): JSON, or else a string.
    flag!(
        "merge resolve",
        "value",
        "/resolutions/0/value",
        serde_json::Value,
        "33k"
    ),
];

/// The flag `--long` of `command`.
pub fn flag(command: &str, long: &str) -> Option<&'static Flag> {
    FLAGS
        .iter()
        .find(|f| f.command == command && f.long == long)
}

/// Which command's words send each method.
pub const COMMANDS: &[(&str, &[&str])] = &[
    ("project.info", &["info"]),
    ("project.edit", &["project", "edit"]),
    ("lib.add", &["lib", "add"]),
    ("lib.list", &["lib", "list"]),
    ("lib.pin", &["lib", "pin"]),
    ("lib.outdated", &["lib", "outdated"]),
    ("lib.parts", &["lib", "parts"]),
    ("lib.fetch", &["lib", "fetch"]),
    ("lib.update", &["lib", "update"]),
    ("lib.uses", &["lib", "uses"]),
    ("symbol.create", &["symbol", "create"]),
    ("symbol.edit", &["symbol", "edit"]),
    ("symbol.show", &["symbol", "show"]),
    ("symbol.list", &["symbol", "list"]),
    ("symbol.scene", &["symbol", "scene"]),
    ("symbol.render", &["symbol", "render"]),
    ("symbol.delete", &["symbol", "delete"]),
    ("footprint.show", &["footprint", "show"]),
    ("footprint.list", &["footprint", "list"]),
    ("footprint.create", &["footprint", "create"]),
    ("footprint.edit", &["footprint", "edit"]),
    ("footprint.delete", &["footprint", "delete"]),
    ("footprint.render", &["footprint", "render"]),
    ("footprint.scene", &["footprint", "scene"]),
    ("libcomp.create", &["libcomp", "create"]),
    ("libcomp.edit", &["libcomp", "edit"]),
    ("libcomp.show", &["libcomp", "show"]),
    ("libcomp.list", &["libcomp", "list"]),
    ("libcomp.datasheet", &["libcomp", "datasheet"]),
    ("libcomp.delete", &["libcomp", "delete"]),
    ("libcomp.sim.set", &["libcomp", "sim", "set"]),
    ("libcomp.sim.clear", &["libcomp", "sim", "clear"]),
    ("libcomp.sim.show", &["libcomp", "sim", "show"]),
    ("libcomp.si.set", &["libcomp", "si", "set"]),
    ("libcomp.si.clear", &["libcomp", "si", "clear"]),
    ("sim.model.check", &["sim", "model", "check"]),
    ("sim.list", &["sim", "list"]),
    ("sim.show", &["sim", "show"]),
    ("sim.nets", &["sim", "nets"]),
    ("sim.create", &["sim", "create"]),
    ("sim.edit", &["sim", "edit"]),
    ("sim.delete", &["sim", "delete"]),
    ("sim.run", &["sim", "run"]),
    ("sim.netlist", &["sim", "netlist"]),
    ("parts.search", &["parts", "search"]),
    ("parts.sync", &["parts", "sync"]),
    ("parts.refresh", &["parts", "refresh"]),
    ("parts.sources", &["parts", "sources"]),
    ("parts.show", &["parts", "show"]),
    ("parts.configure", &["parts", "configure"]),
    ("import.kicad", &["import", "kicad"]),
    ("import.altium", &["import", "altium"]),
    ("import.design", &["import", "design"]),
    ("import.list", &["import", "list"]),
    ("import.show", &["import", "show"]),
    ("import.forget", &["import", "forget"]),
    ("import.update", &["import", "update"]),
    ("import.check", &["import", "check"]),
    ("rail.add", &["rail", "add"]),
    ("rail.edit", &["rail", "edit"]),
    ("tag", &["tag"]),
    ("annotate", &["annotate"]),
    ("annotate.lock", &["annotate", "lock"]),
    ("annotate.unlock", &["annotate", "unlock"]),
    ("rail.delete", &["rail", "delete"]),
    ("rail.list", &["rail", "list"]),
    ("class.add", &["class", "add"]),
    ("class.edit", &["class", "edit"]),
    ("class.delete", &["class", "delete"]),
    ("class.list", &["class", "list"]),
    ("design.create", &["design", "create"]),
    ("design.edit", &["design", "edit"]),
    ("design.delete", &["design", "delete"]),
    ("design.list", &["design", "list"]),
    ("board.create", &["board", "create"]),
    ("preset.list", &["preset", "list"]),
    ("preset.show", &["preset", "show"]),
    ("preset.stackups", &["preset", "stackups"]),
    ("preset.create", &["preset", "create"]),
    ("preset.edit", &["preset", "edit"]),
    ("preset.delete", &["preset", "delete"]),
    ("board.edit", &["board", "edit"]),
    ("board.delete", &["board", "delete"]),
    ("board.list", &["board", "list"]),
    ("board.show", &["board", "show"]),
    ("board.place", &["board", "place"]),
    ("board.unplace", &["board", "unplace"]),
    ("board.render", &["board", "render"]),
    ("board.route", &["board", "route"]),
    ("board.pair", &["board", "pair"]),
    ("board.lanes", &["board", "lanes"]),
    ("board.tune", &["board", "tune"]),
    ("board.track.add", &["board", "track", "add"]),
    ("board.track.edit", &["board", "track", "edit"]),
    ("board.track.delete", &["board", "track", "delete"]),
    ("board.track.drag", &["board", "track", "drag"]),
    ("board.via.move", &["board", "via", "move"]),
    ("board.via.add", &["board", "via", "add"]),
    ("board.via.edit", &["board", "via", "edit"]),
    ("board.via.delete", &["board", "via", "delete"]),
    ("board.hole.add", &["board", "hole", "add"]),
    ("board.hole.delete", &["board", "hole", "delete"]),
    ("board.drc", &["board", "drc"]),
    ("board.status", &["board", "status"]),
    ("board.rules.show", &["board", "rules", "show"]),
    ("board.rules.set", &["board", "rules", "set"]),
    ("board.rules.unset", &["board", "rules", "unset"]),
    ("board.rules.explain", &["board", "rules", "explain"]),
    ("board.rules.add", &["board", "rules", "add"]),
    ("board.rules.edit", &["board", "rules", "edit"]),
    ("board.rules.remove", &["board", "rules", "remove"]),
    ("board.rules.severity", &["board", "rules", "severity"]),
    ("board.rules.kinds", &["board", "rules", "kinds"]),
    ("board.waive", &["board", "waive"]),
    ("board.waive_import", &["board", "waive"]),
    ("board.measure", &["board", "measure"]),
    ("board.near", &["board", "near"]),
    ("board.overlaps", &["board", "overlaps"]),
    ("board.describe", &["board", "describe"]),
    ("board.find_site", &["board", "find-site"]),
    ("board.unroute", &["board", "unroute"]),
    ("board.fanout", &["board", "fanout"]),
    ("board.swap", &["board", "swap"]),
    ("board.stackup", &["board", "stackup"]),
    ("board.impedance", &["board", "impedance"]),
    ("board.length", &["board", "length"]),
    ("board.ratsnest", &["board", "ratsnest"]),
    ("board.scene", &["board", "scene"]),
    ("board.group.list", &["board", "group", "list"]),
    ("board.keepout.add", &["board", "keepout", "add"]),
    ("board.pi.run", &["board", "pi", "run"]),
    ("board.si.channel.add", &["board", "si", "channel", "add"]),
    ("board.si.channel.edit", &["board", "si", "channel", "edit"]),
    (
        "board.si.channel.delete",
        &["board", "si", "channel", "delete"],
    ),
    ("board.si.channel.list", &["board", "si", "channel", "list"]),
    ("board.si.channel.show", &["board", "si", "channel", "show"]),
    ("board.si.run", &["board", "si", "run"]),
    (
        "board.si.touchstone.check",
        &["board", "si", "touchstone", "check"],
    ),
    ("board.text.add", &["board", "text", "add"]),
    ("board.drawing.add", &["board", "drawing", "add"]),
    ("board.drawing.edit", &["board", "drawing", "edit"]),
    ("board.drawing.delete", &["board", "drawing", "delete"]),
    ("board.document.create", &["board", "document", "create"]),
    ("board.document.list", &["board", "document", "list"]),
    ("board.document.show", &["board", "document", "show"]),
    (
        "board.document.describe",
        &["board", "document", "describe"],
    ),
    ("board.document.lint", &["board", "document", "lint"]),
    ("board.lint", &["board", "lint"]),
    ("board.lint.configure", &["board", "lint", "configure"]),
    ("board.lint.rule.list", &["board", "lint", "rule", "list"]),
    ("board.lint.rule.test", &["board", "lint", "rule", "test"]),
    ("board.document.edit", &["board", "document", "edit"]),
    ("board.document.layout", &["board", "document", "layout"]),
    ("board.document.render", &["board", "document", "render"]),
    ("board.document.export", &["board", "document", "export"]),
    ("board.document.delete", &["board", "document", "delete"]),
    ("board.document.rename", &["board", "document", "rename"]),
    ("board.keepout.edit", &["board", "keepout", "edit"]),
    ("board.keepout.delete", &["board", "keepout", "delete"]),
    ("board.room.add", &["board", "room", "add"]),
    ("board.room.edit", &["board", "room", "edit"]),
    ("board.room.delete", &["board", "room", "delete"]),
    ("board.pour.add", &["board", "pour", "add"]),
    ("board.pour.edit", &["board", "pour", "edit"]),
    ("board.pour.delete", &["board", "pour", "delete"]),
    ("board.group.move", &["board", "group", "move"]),
    ("board.group.flip", &["board", "group", "flip"]),
    ("board.mcad", &["board", "mcad"]),
    ("board.model3d", &["board", "model3d"]),
    ("board.model_mesh", &["board", "model-mesh"]),
    ("board.envelope.apply", &["board", "envelope", "apply"]),
    ("board.envelope.detach", &["board", "envelope", "detach"]),
    ("board.export", &["board", "export"]),
    ("block.create", &["block", "create"]),
    ("block.edit", &["block", "edit"]),
    ("harness.create", &["harness", "create"]),
    ("harness.edit", &["harness", "edit"]),
    ("harness.show", &["harness", "show"]),
    ("harness.list", &["harness", "list"]),
    ("harness.remove", &["harness", "remove"]),
    ("block.show", &["block", "show"]),
    ("block.list", &["block", "list"]),
    ("block.delete", &["block", "delete"]),
    ("component.add", &["component", "add"]),
    ("component.edit", &["component", "edit"]),
    ("component.delete", &["component", "delete"]),
    ("component.show", &["component", "show"]),
    ("connect", &["connect"]),
    ("disconnect", &["disconnect"]),
    ("nc", &["nc"]),
    ("net.add", &["net", "add"]),
    ("net.edit", &["net", "edit"]),
    ("net.rename", &["net", "rename"]),
    ("net.join", &["net", "join"]),
    ("net.delete", &["net", "delete"]),
    ("net.show", &["net", "show"]),
    ("instance.add", &["instance", "add"]),
    ("instance.edit", &["instance", "edit"]),
    ("instance.delete", &["instance", "delete"]),
    ("instance.show", &["instance", "show"]),
    ("netlist", &["netlist"]),
    ("erc", &["erc"]),
    ("erc.waive", &["erc", "waive"]),
    ("erc.configure", &["erc", "configure"]),
    ("lint.get", &["lint"]),
    ("lint.configure", &["lint", "configure"]),
    ("lint.rule.add", &["lint", "rule", "add"]),
    ("lint.rule.edit", &["lint", "rule", "edit"]),
    ("lint.rule.remove", &["lint", "rule", "remove"]),
    ("lint.rule.show", &["lint", "rule", "show"]),
    ("lint.rule.list", &["lint", "rule", "list"]),
    ("lint.rule.test", &["lint", "rule", "test"]),
    ("lint.test", &["lint", "test"]),
    ("lib.check", &["lib", "check"]),
    ("style.get", &["style"]),
    ("style.explain", &["style", "explain"]),
    ("style.set", &["style", "set"]),
    ("style.unset", &["style", "unset"]),
    ("style.rule", &["style", "rule", "add"]),
    ("style.palette", &["style", "palette", "set"]),
    ("style.title_block", &["style", "title-block"]),
    ("style.title_block.set", &["style", "title-block", "set"]),
    ("style.lock", &["style", "lock"]),
    ("title_block.put", &["title-block", "put"]),
    ("title_block.show", &["title-block", "show"]),
    ("title_block.list", &["title-block", "list"]),
    ("title_block.remove", &["title-block", "remove"]),
    ("pdm.init", &["pdm", "init"]),
    ("pdm.new_id", &["pdm", "new-id"]),
    ("pdm.config", &["pdm", "config"]),
    ("pdm.configure", &["pdm", "configure"]),
    ("props.get", &["props", "show"]),
    ("props.set", &["props", "set"]),
    ("release.propose", &["release", "propose"]),
    ("release.obsolete", &["release", "obsolete"]),
    ("release.list", &["release", "list"]),
    ("release.check", &["release", "check"]),
    ("release.sync", &["release", "sync"]),
    ("release.package", &["release", "package"]),
    ("release.package.verify", &["release", "package", "verify"]),
    ("bom.get", &["bom"]),
    ("bom.diff", &["bom", "diff"]),
    ("bom.where_used", &["where-used"]),
    ("standards.get", &["standards"]),
    ("standards.set", &["standards", "set"]),
    ("check", &["check"]),
    ("diff", &["diff"]),
    ("doctor", &["doctor"]),
    ("doctor.repair", &["doctor"]),
    ("merge.status", &["merge", "status"]),
    ("merge.resolve", &["merge", "resolve"]),
    ("layout", &["layout"]),
    ("layout.place", &["place"]),
    ("layout.instructions", &["place"]),
    ("describe", &["describe"]),
    ("render", &["render"]),
    ("output", &["output"]),
    ("scene", &["scene"]),
    ("resolve", &["resolve"]),
    ("query", &["query"]),
    ("review.brief", &["review", "brief"]),
    ("review.checklist.run", &["review", "checklist", "run"]),
    ("review.checklist.list", &["review", "checklist", "list"]),
    ("review.record.add", &["review", "record", "add"]),
    ("review.record.finding", &["review", "record", "finding"]),
    ("review.record.close", &["review", "record", "resolve"]),
    ("review.record.edit", &["review", "record", "edit"]),
    ("review.record.verdict", &["review", "record", "verdict"]),
    ("review.record.list", &["review", "record", "list"]),
    ("review.record.show", &["review", "record", "show"]),
    ("comment.add", &["comment", "add"]),
    ("comment.list", &["comments"]),
    ("comment.show", &["comment", "show"]),
    ("comment.reply", &["comment", "reply"]),
    ("comment.claim", &["comment", "claim"]),
    ("comment.resolve", &["comment", "resolve"]),
    ("comment.reject", &["comment", "reject"]),
    ("comment.reopen", &["comment", "reopen"]),
    ("comment.edit", &["comment", "edit"]),
    ("comment.delete", &["comment", "delete"]),
    ("comment.apply", &["comment", "apply"]),
    ("assuming", &["assume"]),
    ("activity.log", &["history"]),
    ("batch", &["batch"]),
    ("undo", &["undo"]),
    ("redo", &["redo"]),
    ("session.hello", &["participants"]),
    ("participant.list", &["participants"]),
    ("compare.set", &["compare"]),
    ("compare.get", &["compare"]),
    ("history.log", &["git", "log"]),
    ("selection.get", &["selection"]),
    ("selection.set", &["select"]),
    ("highlight.set", &["highlight"]),
    ("highlight.clear", &["highlight"]),
    ("activity.set", &["status"]),
    ("view.get", &["view"]),
    ("view.set", &["view", "set"]),
    ("view.show", &["view", "show"]),
    ("subscribe", &["watch"]),
    ("request.cancel", &["cancel"]),
    ("daemon.status", &["daemon", "status"]),
    ("daemon.shutdown", &["daemon", "stop"]),
];

pub fn command_of(method: &str) -> Option<&'static [&'static str]> {
    COMMANDS.iter().find(|(m, _)| *m == method).map(|(_, w)| *w)
}

pub fn method_of(words: &[&str]) -> Option<&'static str> {
    COMMANDS.iter().find(|(_, w)| *w == words).map(|(m, _)| *m)
}

/// Every method's params schema: `Request`'s `oneOf` arm for it, its
/// `params` with the `$defs` it refers to.
pub(crate) static PARAMS: LazyLock<std::collections::BTreeMap<String, Value>> =
    LazyLock::new(|| {
        let root = schema_of::<crate::proto::Request>().to_value();
        let mut defs = root.get("$defs").cloned().unwrap_or(Value::Null);
        // Each arm is a `$ref` to its method's definition (`Request` derives
        // with ref variants); those definitions are the arms, not types a
        // method's params refer to, so they leave `$defs`.
        let arms: Vec<Value> = root["oneOf"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|arm| {
                match arm["$ref"]
                    .as_str()
                    .and_then(|r| r.strip_prefix("#/$defs/"))
                {
                    Some(name) => defs[name].clone(),
                    None => arm.clone(),
                }
            })
            .collect();
        if let Some(d) = defs.as_object_mut() {
            for arm in &arms {
                if let Some(m) = arm["properties"]["method"]["const"].as_str() {
                    d.remove(m);
                }
            }
        }
        arms.iter()
            .filter_map(|arm| {
                let method = arm["properties"]["method"]["const"].as_str()?.to_owned();
                let mut params = arm["properties"]["params"].clone();
                if let Some(o) = params.as_object_mut() {
                    o.insert(
                        "$schema".into(),
                        "https://json-schema.org/draft/2020-12/schema".into(),
                    );
                    o.insert("$defs".into(), defs.clone());
                }
                Some((method, params))
            })
            .collect()
    });

/// `method`'s params schema.
pub fn params(method: &str) -> Option<Value> {
    PARAMS.get(method).cloned()
}

/// One command's schema: `{command, method, params, flags, examples}`
/// and, where its shape is promised ([`answer::of`]), `answer`. A command
/// that sends more than one method (`compare`) answers its first's.
pub fn for_command(words: &[&str]) -> Option<Value> {
    Some(entry(method_of(words)?, words))
}

/// [`for_command`] for `method`, sent by `words`.
fn entry(method: &str, words: &[&str]) -> Value {
    let command = words.join(" ");
    let mut flags = serde_json::Map::new();
    let mut examples = serde_json::Map::new();
    for f in FLAGS.iter().filter(|f| f.command == command) {
        flags.insert(format!("--{}", f.long), (f.schema)().to_value());
        examples.insert(format!("--{}", f.long), (f.example)());
    }
    let mut out = serde_json::json!({
        "command": command,
        "method": method,
        "params": params(method).unwrap_or(Value::Bool(true)),
        "flags": flags,
        "examples": examples,
    });
    if let Some(a) = answer::of(method) {
        out["answer"] = a;
    }
    out
}

/// `ryueda schema`'s answer: one command's ([`for_command`]), or with
/// `all` every method's, in [`COMMANDS`]' order (a command that sends two
/// methods is listed with each).
pub fn answer_for(words: &[String], all: bool) -> Result<Value> {
    if all {
        let commands: Vec<Value> = COMMANDS.iter().map(|(m, w)| entry(m, w)).collect();
        return Ok(serde_json::json!({ "commands": commands }));
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    for_command(&words).ok_or_else(|| {
        let mut seen = std::collections::BTreeSet::new();
        let known: Vec<String> = COMMANDS
            .iter()
            .map(|(_, w)| w.join(" "))
            .filter(|w| seen.insert(w.clone()))
            .collect();
        crate::error::Error::new(
            crate::error::Code::InvalidParam,
            format!(
                "no command `{}` sends a request; `ryueda schema --all` lists them",
                words.join(" ")
            ),
        )
        .with("param", "words")
        .with("known", known)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_method_names_its_command_once() {
        let mut seen = std::collections::BTreeSet::new();
        for (method, words) in COMMANDS {
            assert!(seen.insert(*method), "{method} twice");
            assert!(!words.is_empty(), "{method}");
        }
        assert_eq!(command_of("board.route"), Some(&["board", "route"][..]));
        assert_eq!(method_of(&["board", "route"]), Some("board.route"));
    }

    #[test]
    fn a_params_schema_is_its_methods_arm() {
        let s = params("board.route").expect("board.route's params");
        assert!(s.to_string().contains("\"board\""), "{s}");
        assert!(params("no.such").is_none());
    }
}
