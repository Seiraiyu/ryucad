//! The live session in process (plan 3.B): a person's window and agents
//! attached to one `Live`, answered by `server::answer` as the daemon
//! answers them, over the sensor breakout laid out. Socket-level runs are
//! `tests/cli.rs`'s.

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/breakout_board.rs"]
mod breakout_board;
#[path = "support/draw.rs"]
mod draw;

use ryu_session::live::{Kind, Live};
use ryueda::Eda;
use ryueda::error::{Code, Error};
use ryueda::session::Session;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The breakout entered by its script and laid out, in `dir`.
fn breakout(dir: &Path) -> PathBuf {
    breakout_then(dir, Vec::new())
}

/// [`breakout`], then `more`'s commands.
fn breakout_then(dir: &Path, more: Vec<Vec<String>>) -> PathBuf {
    let board = dir.join("board");
    std::fs::create_dir_all(&board).unwrap();
    let run = |args: &[&str]| {
        let mut cmd = assert_cmd::Command::cargo_bin("ryueda").unwrap();
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(&board)
            .env("RYUEDA_NO_DAEMON", "1")
            .env("RYUEDA_ID_SEED", "live")
            .env("RYUEDA_CONFIG_DIR", dir.join("config"))
            .env("RYUEDA_CACHE_DIR", dir.join("cache"));
        for v in ryueda_parts::distributor::env_vars() {
            cmd.env_remove(v);
        }
        // No KiCad of this machine's: a scenario sets its own.
        for v in ryueda_parts::kicad::env_vars() {
            cmd.env_remove(v);
        }
        cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
        let out = cmd.args(args).output().unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
    };
    run(&["init"]);
    for (path, text) in breakout::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in breakout::script() {
        run(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    run(&["layout"]);
    for args in more {
        run(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    board
}

/// A session and its live participants, as a daemon holds them.
struct Here {
    session: Session,
    live: Live<Eda>,
}

impl Here {
    fn open(board: &Path) -> Here {
        Here {
            session: Session::open(board).unwrap(),
            live: Live::new(),
        }
    }

    fn human(&mut self, name: &str) -> String {
        self.live.hello(Kind::Human, Some(name), None).unwrap()
    }

    /// `method` asked by `me` (the default agent when `None`).
    fn ask(&mut self, me: Option<&str>, method: &str, params: Value) -> Result<Value, Error> {
        let req = ryueda::proto::Call::from_rpc(method, Some(params))?;
        let job = ryu_session::job::Job::default();
        let a = ryueda::server::answer(&mut self.session, Some(&mut self.live), me, req, &job)?;
        Ok(a.into_json()?.result)
    }
}

#[test]
fn an_agent_reads_what_the_person_points_at() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Here::open(&breakout(dir.path()));
    // Nobody attached: nobody's selection.
    assert_eq!(
        h.ask(None, "selection.get", json!({})).unwrap(),
        json!({"participant": null, "selection": [], "objects": []})
    );
    let dana = h.human("Dana");
    let s = h
        .ask(
            Some(&dana),
            "selection.set",
            json!({"refs": ["breakout/r1", "breakout/sda"]}),
        )
        .unwrap();
    assert_eq!(s["selection"], json!(["breakout/r1", "breakout/sda"]));
    h.ask(
        Some(&dana),
        "selection.set",
        json!({"refs": ["breakout/r1/1"], "mode": "add"}),
    )
    .unwrap();
    h.ask(
        Some(&dana),
        "selection.set",
        json!({"refs": ["breakout/sda"], "mode": "remove"}),
    )
    .unwrap();
    // The agent names no one and reads the person's.
    let got = h.ask(None, "selection.get", json!({})).unwrap();
    assert_eq!(got["participant"], json!(dana));
    assert_eq!(got["selection"], json!(["breakout/r1", "breakout/r1/1"]));
    assert_eq!(
        got["objects"],
        json!([
            {"ref": "breakout/r1", "kind": "component", "block": "breakout"},
            {"ref": "breakout/r1/1", "kind": "pin", "block": "breakout"}
        ])
    );
    // Naming nothing is refused, with the closest names; removing what
    // is gone is not.
    let e = h
        .ask(
            Some(&dana),
            "selection.set",
            json!({"refs": ["breakout/r9"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, Code::RefUnresolved);
    assert!(
        e.details["closest"]
            .as_array()
            .unwrap()
            .contains(&json!("breakout/r1"))
    );
    h.ask(
        Some(&dana),
        "selection.set",
        json!({"refs": ["breakout/r9"], "mode": "remove"}),
    )
    .unwrap();
    // Two people: the agent names one.
    let erin = h.human("Erin");
    assert_eq!(
        h.ask(None, "selection.get", json!({})).unwrap_err().code,
        Code::AmbiguousParticipant
    );
    assert_eq!(
        h.ask(None, "selection.get", json!({"participant": erin}))
            .unwrap()["selection"],
        json!([])
    );
}

#[test]
fn an_agents_highlights_are_everyones_to_see() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Here::open(&breakout(dir.path()));
    let dana = h.human("Dana");
    h.ask(
        None,
        "highlight.set",
        json!({"refs": ["breakout/r1", "breakout/r2"], "style": "pending", "label": "pull-ups"}),
    )
    .unwrap();
    let v = h
        .ask(None, "highlight.set", json!({"refs": ["breakout/sda"]}))
        .unwrap();
    assert_eq!(v["highlights"].as_array().unwrap().len(), 2, "{v}");
    // Every participant's JSON, the person's window's included, shows them.
    let list = h.ask(Some(&dana), "participant.list", json!({})).unwrap();
    let agent = list["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "agent")
        .unwrap();
    assert_eq!(
        agent["highlights"][0],
        json!({"style": "pending", "label": "pull-ups", "entities": ["breakout/r1", "breakout/r2"]})
    );
    assert_eq!(agent["highlights"][1]["style"], "note");
    let e = h
        .ask(None, "highlight.set", json!({"refs": ["breakout/nope"]}))
        .unwrap_err();
    assert_eq!(e.code, Code::RefUnresolved);
    let v = h
        .ask(None, "highlight.clear", json!({"style": "pending"}))
        .unwrap();
    assert_eq!(
        v["highlights"],
        json!([{"style": "note", "label": null, "entities": ["breakout/sda"]}])
    );
    assert_eq!(
        h.ask(None, "highlight.clear", json!({})).unwrap()["highlights"],
        json!([])
    );
}

#[test]
fn an_agent_says_what_it_is_doing() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Here::open(&breakout(dir.path()));
    let v = h
        .ask(
            None,
            "activity.set",
            json!({"status": "pulling up SDA", "refs": ["breakout/r1"]}),
        )
        .unwrap();
    assert_eq!(
        v["status"],
        json!({"text": "pulling up SDA", "entities": ["breakout/r1"]})
    );
    let e = h
        .ask(None, "activity.set", json!({"status": "x".repeat(201)}))
        .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    let e = h
        .ask(
            None,
            "activity.set",
            json!({"status": "x", "refs": ["breakout/zz"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, Code::RefUnresolved);
    assert_eq!(
        h.ask(None, "activity.set", json!({"status": ""})).unwrap()["status"],
        Value::Null
    );
}

#[test]
fn a_window_says_where_it_looks() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Here::open(&breakout(dir.path()));
    let dana = h.human("Dana");
    // A block alone: its first sheet, the design that places it.
    let v = h
        .ask(Some(&dana), "view.set", json!({"block": "sensor"}))
        .unwrap();
    let sheet = v["view"]["sheet"].as_str().unwrap().to_owned();
    assert_eq!(v["view"]["block"], "sensor");
    assert!(v["view"]["design"].is_string(), "{v}");
    assert_eq!(v["view"]["shown_by"], json!(dana));
    // The camera moves on the same sheet.
    let cam = json!({"centre_nm": [10_000_000, 5_000_000], "zoom_nm_per_pt": 20_000});
    h.ask(
        Some(&dana),
        "view.set",
        json!({"block": "sensor", "sheet": sheet, "camera": cam}),
    )
    .unwrap();
    // An agent reads the person's view.
    let got = h.ask(None, "view.get", json!({})).unwrap();
    assert_eq!(
        (&got["participant"], &got["view"]["camera"]),
        (&json!(dana), &cam)
    );
    let e = h
        .ask(
            Some(&dana),
            "view.set",
            json!({"block": "sensor", "sheet": "nope"}),
        )
        .unwrap_err();
    assert_eq!(e.code, Code::SheetNotFound);
    assert_eq!(e.details["sheets"][0]["sheet"], json!(sheet));
    let e = h
        .ask(
            Some(&dana),
            "view.set",
            json!({"block": "sensor", "camera": {"centre_nm": [0, 0], "zoom_nm_per_pt": 0}}),
        )
        .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert_eq!(
        h.ask(Some(&dana), "view.set", json!({"block": "nope"}))
            .unwrap_err()
            .code,
        Code::NotFound
    );
}

/// A window showing a board (design 1035): `view.set` with `board` keeps
/// the sheet, names the board by ID, and sheet params leave the board.
#[test]
fn a_window_says_which_board_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Here::open(&breakout_then(dir.path(), breakout_board::script()));
    let dana = h.human("Dana");
    let v = h
        .ask(Some(&dana), "view.set", json!({"block": "breakout"}))
        .unwrap();
    let sheet = v["view"]["sheet"].clone();
    let cam = json!({"centre_nm": [10_000_000, 7_000_000], "zoom_nm_per_pt": 20_000});
    // By name: the view names it by ID.
    let v = h
        .ask(
            Some(&dana),
            "view.set",
            json!({"board": {"id": "breakout", "side": "bottom", "camera": cam}}),
        )
        .unwrap();
    assert_eq!(
        v["view"]["board"],
        json!({"id": breakout_board::BOARD, "side": "bottom", "camera": cam})
    );
    assert_eq!(
        (&v["view"]["block"], &v["view"]["sheet"]),
        (&json!("breakout"), &sheet)
    );
    let got = h.ask(None, "view.get", json!({})).unwrap();
    assert_eq!(got["view"]["board"]["id"], breakout_board::BOARD);
    for (params, code) in [
        (json!({"board": {"id": "nope"}}), Code::BoardNotFound),
        (
            json!({"board": {"id": "breakout", "side": "left"}}),
            Code::InvalidParam,
        ),
        (
            json!({"board": {"id": "breakout", "camera": {"centre_nm": [0, 0], "zoom_nm_per_pt": 0}}}),
            Code::InvalidParam,
        ),
        (
            json!({"board": {"id": "breakout"}, "block": "breakout"}),
            Code::InvalidParam,
        ),
    ] {
        let e = h.ask(Some(&dana), "view.set", params.clone()).unwrap_err();
        assert_eq!(e.code, code, "{params}");
    }
    // A refusal leaves the board as it was.
    let got = h.ask(None, "view.get", json!({})).unwrap();
    assert_eq!(got["view"]["board"]["side"], "bottom");
    // Sheet params: the board is left.
    let v = h
        .ask(Some(&dana), "view.set", json!({"block": "breakout"}))
        .unwrap();
    assert!(v["view"]["board"].is_null(), "{v}");
    // Shown a pad on the board, by ID: the side it is on, framed.
    let pad = format!("{}:R1/1", breakout_board::BOARD);
    let v = h.ask(None, "view.show", json!({"ref": pad})).unwrap();
    assert_eq!(v["shown"], json!([dana]));
    assert!(v.get("view").is_none(), "shown to everyone: {v}");
    let got = h.ask(None, "view.get", json!({})).unwrap();
    assert_eq!(got["view"]["board"]["side"], "top", "{got}");
    assert_eq!(got["view"]["board"]["camera"], v["camera"]);
    // To one participant, the answer says where it left them (#2543).
    let v = h
        .ask(
            Some(&dana),
            "view.show",
            json!({"ref": pad, "participant": dana}),
        )
        .unwrap();
    let got = h.ask(None, "view.get", json!({})).unwrap();
    assert_eq!(v["view"], got["view"]);
    assert_eq!(v["view"]["board"]["side"], "top");
    let e = h
        .ask(
            None,
            "view.show",
            json!({"ref": format!("{}:R99", breakout_board::BOARD)}),
        )
        .unwrap_err();
    assert_eq!(e.code, Code::BoardReferenceNotFound);
}

#[test]
fn an_agent_shows_the_person_what_it_means() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Here::open(&breakout(dir.path()));
    // Nobody attached: refused only if it names or draws nothing.
    let v = h
        .ask(None, "view.show", json!({"ref": "sensor/c1"}))
        .unwrap();
    assert_eq!(v["shown"], json!([]));
    let dana = h.human("Dana");
    h.ask(Some(&dana), "view.set", json!({"block": "breakout"}))
        .unwrap();
    let v = h
        .ask(None, "view.show", json!({"ref": "sensor/c1"}))
        .unwrap();
    assert_eq!(v["shown"], json!([dana]));
    let agent = h
        .live
        .participants()
        .find(|x| x.name == "agent")
        .unwrap()
        .id
        .clone();
    let seen = h.live.get(&dana).unwrap().clone();
    assert_eq!(seen.selection, vec!["sensor/c1".to_owned()]);
    assert_eq!(seen.view.block.as_deref(), Some("sensor"));
    assert_eq!(seen.view.shown_by.as_deref(), Some(agent.as_str()));
    // The camera frames c1's box as the scene gives it.
    let s = h
        .ask(
            Some(&dana),
            "scene",
            json!({"block": "sensor", "sheet": seen.view.sheet}),
        )
        .unwrap();
    let c1 = s["owners"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["ref"] == "sensor/c1")
        .unwrap();
    let b = |i: usize, k: usize| c1["box"][i][k].as_i64().unwrap();
    let boxed = ryusch::geom::Rect::new([b(0, 0), b(0, 1)], [b(1, 0), b(1, 1)]);
    assert_eq!(seen.view.camera, Some(ryueda::view::Camera::framing(boxed)));
    // Shown to one participant, the answer says where it left them (#2543).
    let v = h
        .ask(
            Some(&dana),
            "view.show",
            json!({"ref": "sensor/c1", "participant": dana}),
        )
        .unwrap();
    let got = h.ask(Some(&dana), "view.get", json!({})).unwrap();
    assert_eq!(v["view"], got["view"]);
    assert_eq!(v["view"]["block"], "sensor");
    assert_eq!(v["view"]["shown_by"], dana.as_str());
    assert_eq!(v["box"], c1["box"]);
    // A pin: framed round where wires meet it.
    h.ask(None, "view.show", json!({"ref": "breakout/r1/1"}))
        .unwrap();
    assert_eq!(
        h.live.get(&dana).unwrap().selection,
        vec!["breakout/r1/1".to_owned()]
    );
    // A net, found by its wires or labels.
    let v = h
        .ask(None, "view.show", json!({"ref": "breakout/sda"}))
        .unwrap();
    assert_eq!(v["block"], "breakout");
    // One participant only: nobody else moves.
    let erin = h.human("Erin");
    let v = h
        .ask(
            None,
            "view.show",
            json!({"ref": "breakout/u2", "participant": erin}),
        )
        .unwrap();
    assert_eq!(v["shown"], json!([erin]));
    assert_eq!(
        h.live.get(&dana).unwrap().selection,
        vec!["breakout/sda".to_owned()]
    );
    let e = h
        .ask(None, "view.show", json!({"ref": "breakout/u9"}))
        .unwrap_err();
    assert_eq!(e.code, Code::RefUnresolved);
}

#[test]
fn what_is_deleted_leaves_every_selection() {
    let dir = tempfile::tempdir().unwrap();
    let board = breakout(dir.path());
    let mut h = Here::open(&board);
    let dana = h.human("Dana");
    h.ask(
        Some(&dana),
        "selection.set",
        json!({"refs": ["breakout/r1", "breakout/r2", "breakout/r2/1"]}),
    )
    .unwrap();
    h.ask(
        None,
        "highlight.set",
        json!({"refs": ["breakout/r2"], "style": "pending"}),
    )
    .unwrap();
    h.ask(
        None,
        "activity.set",
        json!({"status": "removing R2", "refs": ["breakout/r2"]}),
    )
    .unwrap();
    // A write through the session.
    h.ask(
        None,
        "component.delete",
        json!({"component": "breakout/r2"}),
    )
    .unwrap();
    let list = h.ask(None, "participant.list", json!({})).unwrap();
    let get = |name: &str| {
        list["participants"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(get("Dana")["selection"], json!(["breakout/r1"]));
    assert_eq!(get("agent")["highlights"], json!([]));
    assert_eq!(get("agent")["status"]["entities"], json!([]));
    // A change from outside: r1's file deleted by hand.
    h.ask(
        Some(&dana),
        "selection.set",
        json!({"refs": ["breakout/r1", "breakout/sda"]}),
    )
    .unwrap();
    std::fs::remove_file(board.join("blocks/breakout/components/r1.json")).unwrap();
    let got = h
        .ask(None, "selection.get", json!({"participant": dana}))
        .unwrap();
    assert_eq!(got["selection"], json!(["breakout/sda"]));
}

#[test]
fn a_viewer_whose_layer_is_gone_is_shown_all_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let board = breakout(dir.path());
    let mut h = Here::open(&board);
    let erin = h.human("Erin");
    let dana = h.human("Dana");
    // Dana looks at the sensor as the breakout's instance s1 places it.
    let v = h
        .ask(
            Some(&dana),
            "view.set",
            json!({"block": "sensor", "layer": "s1"}),
        )
        .unwrap();
    assert_eq!(v["view"]["layer"], "s1");
    h.ask(Some(&erin), "view.set", json!({"block": "breakout"}))
        .unwrap();
    // The instance goes: no layer s1 is left to lay Dana's view out in.
    std::fs::remove_file(board.join("blocks/breakout/instances/s1.json")).unwrap();
    let v = h
        .ask(None, "view.show", json!({"ref": "sensor/c1"}))
        .unwrap();
    let mut shown: Vec<String> = v["shown"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_owned())
        .collect();
    shown.sort();
    let mut both = vec![erin.clone(), dana.clone()];
    both.sort();
    assert_eq!(shown, both);
    // Everyone moved, Dana to where it is for no one in particular.
    for id in [&erin, &dana] {
        let seen = h.live.get(id).unwrap().clone();
        assert_eq!(seen.selection, vec!["sensor/c1".to_owned()], "{id}");
        assert_eq!(seen.view.block.as_deref(), Some("sensor"), "{id}");
        assert_eq!(seen.view.sheet.as_deref(), v["sheet"].as_str(), "{id}");
        assert_eq!(seen.view.layer, None, "{id}");
    }
}
