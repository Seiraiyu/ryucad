"""Checks fixture.py turns a round's call log into the committed fixture, and
outside-check.py finds each fault in shapes made by hand.

Run: python3 -I scripts/board-round/test-fixture.py
"""

import importlib.machinery
import importlib.util
import json
import math
import os
import unittest


def load(name, file):
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), file)
    loader = importlib.machinery.SourceFileLoader(name, path)
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(module)
    return module


fx = load("board_fixture", "fixture.py")
oc = load("outside_check", "outside-check.py")


def call(args, exit=0, result=None):
    answer = {"ok": exit == 0, "result": result or {}}
    return json.dumps({"args": args, "exit": exit, "answer": answer})


class Command(unittest.TestCase):
    def test_writes_are_found_past_global_flags(self):
        args = ["--pretty", "board", "track", "add", "b", "--net", "sda",
                "--layer", "top", "--path", "1,1", "R1/1"]
        self.assertEqual(fx.command(args), ("board", "track", "add"))
        self.assertEqual(fx.command(["-C", "p", "board", "place", "b", "R1", "--at", "1,2"]),
                         ("board", "place"))
        self.assertEqual(fx.command(["undo"]), ("undo",))
        # ryueda 22.C's round gate-altium-3: a footprint swapped on the
        # board, and the connections taken off a part.
        self.assertEqual(
            fx.command(["--brief", "board", "swap", "b", "C8", "--footprint", "f"]),
            ("board", "swap"))
        self.assertEqual(fx.command(["board", "unroute", "b", "C8"]), ("board", "unroute"))

    def test_reads_are_not_writes(self):
        for args in (["board", "show", "b", "--pads"], ["board", "drc", "b"],
                     ["board", "render", "b", "--out", "x.png"],
                     ["board", "export", "b", "--out", "fab"], ["netlist"], ["--help"],
                     ["board", "create", "--help"], ["board", "track", "add", "-h"],
                     ["board", "via", "delete", "help"]):
            self.assertIsNone(fx.command(args), args)

    def test_flags_dropped(self):
        self.assertEqual(
            fx.stripped(["--pretty", "-C", "p", "board", "place", "b", "R1", "--at", "1,2",
                         "--expect", "r1", "--expect=r2", "--as=me", "--no-daemon"]),
            ["board", "place", "b", "R1", "--at", "1,2"])


class Pinned(unittest.TestCase):
    def test_an_add_takes_its_answered_id(self):
        args = ["board", "via", "add", "b", "--net", "rail:gnd", "--at", "3,4"]
        got = fx.pinned(("board", "via", "add"), args,
                        {"result": {"vias": [{"id": "v9"}]}})
        self.assertEqual(got, args + ["--id", "v9"])

    def test_a_given_id_stays(self):
        args = ["board", "hole", "add", "b", "--at", "3,4", "--drill", "3.2", "--id=h1"]
        self.assertEqual(fx.pinned(("board", "hole", "add"), args,
                                   {"result": {"holes": [{"id": "h1"}]}}), args)

    def test_ops_take_their_ids_in_order(self):
        ops = json.dumps([{"net": "sda", "layer": "top", "path": ["R1/1", "R2/1"]},
                          {"net": "scl", "layer": "top", "path": ["R1/2", "R2/2"], "id": "keep"}])
        got = fx.pinned(("board", "track", "add"), ["board", "track", "add", "b", "--ops", ops],
                        {"result": {"tracks": [{"id": "t1"}, {"id": "keep"}]}})
        asks = json.loads(got[-1])
        self.assertEqual([a["id"] for a in asks], ["t1", "keep"])

    def test_a_board_takes_its_reference(self):
        args = ["board", "create", "Main", "--design", "board", "--rect", "20,15"]
        got = fx.pinned(("board", "create"), args, {"result": {"reference": "board/k2"}})
        self.assertEqual(got, args + ["--id", "k2"])


class Log(unittest.TestCase):
    def test_failed_calls_and_undone_writes_are_left_out(self):
        lines = [
            call(["board", "create", "M", "--design", "board", "--rect", "9,9"],
                 result={"reference": "board/m"}),
            call(["board", "place", "m", "R1", "--at", "1,1"]),
            call(["board", "place", "m", "R2", "--at", "x"], exit=2),
            call(["board", "place", "m", "R2", "--at", "2,2"]),
            call(["undo"]),
            call(["board", "place", "m", "R2", "--at", "3,3"]),
            call(["board", "place", "m", "R3", "--at", "4,4"]),
            call(["undo"]),
            call(["redo"]),
            call(["board", "show", "m"]),
        ]
        applied, other = fx.fixture(lines)
        self.assertEqual([a for _, a in applied], [
            ["board", "create", "M", "--design", "board", "--rect", "9,9", "--id", "m"],
            ["board", "place", "m", "R1", "--at", "1,1"],
            ["board", "place", "m", "R2", "--at", "3,3"],
            ["board", "place", "m", "R3", "--at", "4,4"],
        ])
        self.assertEqual(other, [["board", "show", "m"]])

    def test_a_new_write_drops_what_redo_would_bring_back(self):
        lines = [
            call(["board", "create", "M", "--design", "board", "--rect", "9,9", "--id", "m"],
                 result={"reference": "board/m"}),
            call(["board", "place", "m", "R1", "--at", "1,1"]),
            call(["undo"]),
            call(["board", "place", "m", "R1", "--at", "2,2"]),
            call(["redo"]),
        ]
        applied, _ = fx.fixture(lines)
        self.assertEqual([a[-1] for _, a in applied], ["m", "2,2"])


class Render(unittest.TestCase):
    def test_rust_source(self):
        applied = [(("board", "create"), ["board", "create", "M", "--design", "board",
                                          "--rect", "9,9", "--id", "m"]),
                   (("board", "track", "add"), ["board", "track", "add", "m", "--ops",
                                                '[{"net":"a\\\\b"}]'])]
        text = fx.render(applied, "board-1")
        self.assertIn('pub const BOARD: &str = "m";', text)
        self.assertIn(r'"[{\"net\":\"a\\\\b\"}]"', text)
        self.assertIn("agent round `board-1`", text)
        self.assertTrue(text.endswith("}\n"))


class Stage7(unittest.TestCase):
    def test_stage_7_writes_are_found(self):
        for args, cmd in (
            (["board", "pour", "add", "b", "--net", "rail:gnd", "--layer", "in1", "--whole"],
             ("board", "pour", "add")),
            (["board", "pour", "edit", "b", "gnd", "--clearance", "0.3mm"], ("board", "pour", "edit")),
            (["board", "pour", "delete", "b", "gnd"], ("board", "pour", "delete")),
            (["board", "keepout", "add", "b", "--rect", "0,0,1,1", "--keep", "vias"],
             ("board", "keepout", "add")),
            (["board", "keepout", "edit", "b", "k1", "--keep", "tracks"], ("board", "keepout", "edit")),
            (["board", "keepout", "delete", "b", "k1"], ("board", "keepout", "delete")),
            (["board", "text", "add", "b", "--layer", "silk.top", "--at", "1,1", "--text", "BUCK"],
             ("board", "text", "add")),
            (["board", "drawing", "add", "b", "--ops", "[]"], ("board", "drawing", "add")),
            (["board", "drawing", "edit", "b", "d1", "--ops", "[]"], ("board", "drawing", "edit")),
            (["board", "drawing", "delete", "b", "d1"], ("board", "drawing", "delete")),
            (["board", "rules", "set", "b", "--class", "power", "track_width=0.5mm"],
             ("board", "rules", "set")),
            (["board", "rules", "unset", "b", "clearance"], ("board", "rules", "unset")),
            (["board", "group", "move", "b", "g", "--by", "1,0"], ("board", "group", "move")),
            (["board", "group", "flip", "b", "g"], ("board", "group", "flip")),
            (["board", "waive", "b", "f1", "--reason", "x"], ("board", "waive")),
            (["board", "place", "b", "C7", "--near", "U1/1", "--within", "2mm"], ("board", "place")),
        ):
            self.assertEqual(fx.command(args), cmd, args)

    def test_stage_7_reads_are_not_writes(self):
        for args in (["board", "rules", "show", "b"], ["board", "rules", "explain", "b", "U1/1"],
                     ["board", "group", "list", "b"], ["board", "measure", "b", "U1/1", "C7/1"],
                     ["board", "ratsnest", "b"], ["board", "status", "b"],
                     ["board", "show", "b", "--pours"], ["preset", "show", "jlc-4l"],
                     ["board", "pour", "add", "--help"]):
            self.assertIsNone(fx.command(args), args)

    def test_flags_values_are_not_words(self):
        args = ["board", "--near", "U1/1", "place", "b", "C7"]
        self.assertEqual(fx.positionals(args), ["board", "place", "b", "C7"])

    def test_a_pour_takes_its_answered_id(self):
        args = ["board", "pour", "add", "b", "--net", "rail:gnd", "--layer", "in1", "--whole"]
        got = fx.pinned(("board", "pour", "add"), args, {"result": {"pours": [{"id": "gnd"}]}})
        self.assertEqual(got, args + ["--id", "gnd"])

    def test_a_text_takes_its_drawing_id(self):
        args = ["board", "text", "add", "b", "--layer", "silk.top", "--at", "1,1", "--text", "BUCK"]
        got = fx.pinned(("board", "text", "add"), args,
                        {"result": {"drawings": [{"id": "d3"}]}})
        self.assertEqual(got, args + ["--id", "d3"])

    def test_drawing_ops_take_their_ids(self):
        ops = json.dumps([{"type": "line", "layer": "silk.top"}])
        got = fx.pinned(("board", "drawing", "add"), ["board", "drawing", "add", "b", "--ops", ops],
                        {"result": {"drawings": [{"id": "d1"}]}})
        self.assertEqual(json.loads(got[-1])[0]["id"], "d1")

    def test_the_bucks_header(self):
        applied = [(("board", "create"), ["board", "create", "B", "--design", "supply",
                                          "--rect", "30,20", "--id", "b"])]
        text = fx.render(applied, "buck-1", "buck")
        self.assertIn("The buck supply's board (design 924, plan 7.G)", text)
        self.assertIn("agent round `buck-1`", text)
        self.assertIn("buck_parts::script()", text)
        self.assertEqual(fx.render(applied, "board-1"), fx.render(applied, "board-1", "breakout"))


class Stage8(unittest.TestCase):
    def test_stage_8_writes_are_found(self):
        for args, cmd in (
            (["board", "route", "b", "--net", "sda", "--from", "U1/1", "--to", "R1/1"],
             ("board", "route")),
            (["board", "pair", "b", "usb_dp", "--from", "J2", "--to", "R5"], ("board", "pair")),
            (["board", "tune", "b", "qspi_sd0", "--track", "t1", "--match"], ("board", "tune")),
            (["board", "track", "drag", "b", "t1", "--segment", "1", "--by", "0,0.2"],
             ("board", "track", "drag")),
            (["board", "via", "move", "b", "v1", "--to", "1,1"], ("board", "via", "move")),
            (["board", "via", "edit", "b", "v1", "--lock"], ("board", "via", "edit")),
        ):
            self.assertEqual(fx.command(args), cmd, args)

    def test_reads_are_not_writes(self):
        for args in (["board", "length", "b"], ["board", "impedance", "b", "--net", "usb_dp"],
                     ["board", "route", "--help"]):
            self.assertIsNone(fx.command(args), args)

    def test_a_dry_run_is_left_out(self):
        calls = [json.dumps({"args": ["board", "route", "b", "--net", "sda", "--from", "U1/1",
                                      "--to", "R1/1", "--dry-run"], "exit": 0,
                             "answer": {"result": {"dry_run": True, "tracks": [{"id": "zz"}]}}})]
        applied, other = fx.fixture(calls)
        self.assertEqual((applied, other), ([], []))

    def test_a_route_is_pinned_and_its_ids_renamed(self):
        route = ["board", "route", "b", "--net", "sda", "--from", "U1/1", "--to", "R1/1"]
        tune = ["board", "tune", "b", "sda", "--track", "k3j", "--target", "12mm"]
        calls = [
            json.dumps({"args": route, "exit": 0, "answer": {"result": {
                "tracks": [{"id": "x9a", "track": {"net": "sda"}},
                           {"id": "k3j", "track": {"net": "sda"}}],
                "vias": [{"id": "q7", "via": {"net": "sda"}}]}}}),
            json.dumps({"args": tune, "exit": 0, "answer": {"result": {}}}),
        ]
        applied, _ = fx.fixture(calls)
        self.assertEqual(applied[0][1], route + ["--id", "r1"])
        self.assertEqual(applied[1][1], ["board", "tune", "b", "sda", "--track", "r1-1",
                                         "--target", "12mm"])

    def test_an_undone_route_names_nothing(self):
        route = ["board", "route", "b", "--net", "sda", "--from", "U1/1", "--to", "R1/1"]
        answer = {"result": {"tracks": [{"id": "x9a", "track": {"net": "sda"}}]}}
        calls = [json.dumps({"args": route, "exit": 0, "answer": answer}),
                 json.dumps({"args": ["undo"], "exit": 0, "answer": {}}),
                 json.dumps({"args": route, "exit": 0, "answer": {"result": {
                     "tracks": [{"id": "y2", "track": {"net": "sda"}}]}}}),
                 json.dumps({"args": ["board", "track", "drag", "b", "y2", "--by", "0,1"],
                             "exit": 0, "answer": {}})]
        applied, _ = fx.fixture(calls)
        self.assertEqual(applied[0][1], route + ["--id", "r1"])
        self.assertEqual(applied[1][1][4], "r1-0")

    def test_a_pair_takes_p_and_n(self):
        pair = ["board", "pair", "b", "usb_dp", "--from", "J2", "--to", "R5"]
        calls = [json.dumps({"args": pair, "exit": 0, "answer": {"result": {
            "pair": ["usb_dp", "usb_dm"],
            "tracks": [{"id": "a", "track": {"net": "usb_dp"}},
                       {"id": "b", "track": {"net": "usb_dp"}},
                       {"id": "c", "track": {"net": "usb_dm"}}],
            "vias": [{"id": "d", "via": {"net": "usb_dm"}}]}}}),
            json.dumps({"args": ["board", "via", "move", "b", "d", "--to", "1,1"], "exit": 0,
                        "answer": {"result": {}}})]
        applied, _ = fx.fixture(calls)
        self.assertEqual(applied[0][1], pair + ["--id", "p1"])
        self.assertEqual(applied[1][1], ["board", "via", "move", "b", "p1-nv0", "--to", "1,1"])

    def test_a_routes_own_id_is_kept(self):
        route = ["board", "route", "b", "--net", "sda", "--from", "U1/1", "--to", "R1/1",
                 "--id", "mine"]
        calls = [json.dumps({"args": route, "exit": 0, "answer": {"result": {
            "tracks": [{"id": "mine-0", "track": {"net": "sda"}}]}}})]
        applied, _ = fx.fixture(calls)
        self.assertEqual(applied[0][1], route)

    def test_ops_are_pinned_and_renamed(self):
        ops = json.dumps({"net": "sda", "from": "track/x9a:end", "to": "R1/1"})
        calls = [
            json.dumps({"args": ["board", "route", "b", "--net", "sda", "--from", "U1/1",
                                 "--to", "R2/1"], "exit": 0, "answer": {"result": {
                "tracks": [{"id": "x9a", "track": {"net": "sda"}}]}}}),
            json.dumps({"args": ["board", "route", "b", "--ops", ops], "exit": 0,
                        "answer": {"result": {"tracks": [{"id": "z1", "track": {"net": "sda"}}]}}}),
        ]
        applied, _ = fx.fixture(calls)
        got = json.loads(applied[1][1][-1])
        self.assertEqual(got["from"], "track/r1-0:end")
        self.assertEqual(got["id"], "r2")

    def test_a_brief_answer_without_tracks_is_refused(self):
        route = ["board", "route", "b", "--net", "sda", "--from", "U1/1", "--to", "R1/1",
                 "--brief"]
        calls = [json.dumps({"args": route, "exit": 0, "answer": {"result": {"drc": {}}}})]
        with self.assertRaises(SystemExit):
            fx.fixture(calls)

    def test_references_in_anchors_are_renamed(self):
        self.assertEqual(fx.rename("track/x9a:end", {"x9a": "r1-0"}), "track/r1-0:end")
        self.assertEqual(fx.rename("track/x9a@1,2", {"x9a": "r1-0"}), "track/r1-0@1,2")
        self.assertEqual(fx.rename("via/q7", {"q7": "r1-v0"}), "via/r1-v0")
        self.assertEqual(fx.rename("R1/1", {"x9a": "r1-0"}), "R1/1")
        self.assertEqual(fx.rename("x9a", {"x9a": "r1-0"}), "x9a")
        self.assertEqual(fx.rename("x9a", {"x9a": "r1-0"}, bare=True), "r1-0")

    def test_every_item_of_a_delete_is_renamed(self):
        route = ["board", "route", "b", "--net", "sda", "--from", "U1/1", "--to", "R1/1"]
        calls = [
            json.dumps({"args": route, "exit": 0, "answer": {"result": {
                "tracks": [{"id": "x9a", "track": {"net": "sda"}},
                           {"id": "k3j", "track": {"net": "sda"}}]}}}),
            json.dumps({"args": ["board", "track", "delete", "b", "t0", "x9a", "k3j"],
                        "exit": 0, "answer": {"result": {}}}),
        ]
        applied, _ = fx.fixture(calls)
        self.assertEqual(applied[1][1], ["board", "track", "delete", "b", "t0", "r1-0", "r1-1"])

    def test_the_rp2040s_header(self):
        applied = [(("board", "create"), ["board", "create", "P", "--design", "pico",
                                          "--rect", "52,22", "--id", "b"])]
        text = fx.render(applied, "rp2040-1", "rp2040")
        self.assertIn("The RP2040's board (design 1036, plan 8.D)", text)
        self.assertIn("rp2040_parts::script()", text)


class OpsFiles(unittest.TestCase):
    """`--ops @FILE` (ryueda 8.D, round rp2040-2): the file is inlined."""

    def call(self, args, answer, **extra):
        e = {"args": args, "exit": 0, "answer": answer}
        e.update(extra)
        return json.dumps(e)

    def test_a_logged_file_is_inlined(self):
        ops = [{"ref": "J3", "at": ["1", "2"]}]
        calls = [self.call(["board", "place", "b", "--ops", "@w/p1.json"], {"result": {}},
                           ops_file=json.dumps(ops))]
        applied, _ = fx.fixture(calls)
        self.assertEqual(json.loads(applied[0][1][-1]), ops)

    def test_a_via_add_is_rebuilt_from_its_answer(self):
        answer = {"result": {"vias": [{"id": "ga", "via": {
            "at": [19400000, 14600000], "diameter_nm": 600000, "drill_nm": 300000,
            "net": "rail:gnd", "format": 1, "kind": "ryueda.via"}}]}}
        calls = [self.call(["board", "via", "add", "b", "--ops", "@gone.json"], answer)]
        applied, _ = fx.fixture(calls)
        self.assertEqual(json.loads(applied[0][1][-1]), [{
            "net": "rail:gnd", "at": [19400000, 14600000], "drill": 300000,
            "diameter": 600000, "id": "ga"}])

    def test_a_file_is_read_from_the_base(self):
        import tempfile, os
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "w"))
            with open(os.path.join(d, "w", "p1.json"), "w") as f:
                f.write('[{"ref":"J3","at":["1","2"]}]')
            calls = [self.call(["board", "place", "b", "--ops", "@w/p1.json"], {"result": {}})]
            applied, _ = fx.fixture(calls, base=d)
            self.assertEqual(json.loads(applied[0][1][-1])[0]["ref"], "J3")

    def test_a_missing_file_is_refused_by_name(self):
        calls = [self.call(["board", "place", "b", "--ops", "@w/nope.json"], {"result": {}})]
        with self.assertRaises(SystemExit) as e:
            fx.fixture(calls, base="/nonexistent")
        self.assertIn("w/nope.json", str(e.exception))

    def test_a_brief_flag_before_the_verb_is_dropped(self):
        args = ["--brief", "board", "via", "add", "b", "--net", "gnd", "--at", "1,1", "--id", "v"]
        applied, _ = fx.fixture([self.call(args, {"result": {"vias": [{"id": "v"}]}})])
        self.assertEqual(applied[0][1][0], "board")


class Enclosure(unittest.TestCase):
    def test_envelope_apply_is_a_write_and_its_check_is_not(self):
        self.assertEqual(fx.command(["board", "envelope", "apply", "b", "/tmp/x/e.json"]),
                         ("board", "envelope", "apply"))
        self.assertEqual(fx.command(["board", "envelope", "detach", "b"]),
                         ("board", "envelope", "detach"))
        self.assertIsNone(fx.command(["board", "envelope", "apply", "b", "e.json", "--check"]))
        self.assertIsNone(fx.command(["board", "mcad", "b", "--out", "pcba"]))

    def test_the_envelopes_path_is_a_placeholder(self):
        line = json.dumps({"args": ["board", "envelope", "apply", "buck", "/tmp/r/e.json"],
                           "exit": 0, "answer": {"ok": True, "result": {}}})
        applied, _ = fx.fixture([line])
        self.assertEqual(applied[0][1], ["board", "envelope", "apply", "buck", "{envelope}"])

    def test_the_enclosure_header_takes_the_bucks_board(self):
        applied = [(("board", "place"), ["board", "place", "buck", "TP3", "--at", "6,2"])]
        text = fx.render(applied, "enclosure-1", "enclosure")
        self.assertIn("pub use super::buck_board::BOARD;", text)
        self.assertIn("agent round `enclosure-1`", text)
        self.assertIn("{envelope}", text)


class Ryucad(unittest.TestCase):
    def entry(self, args, result, exit=0):
        return json.dumps({"args": args, "exit": exit,
                           "answer": {"ok": exit == 0, "result": result}})

    def test_writes_and_reads(self):
        for args in (["import", "/tmp/r/pcba/buck.pcba.json", "--solid"],
                     ["feature", "add", "enclosure", "instance", "--of", "buck"],
                     ["feature", "edit", "enclosure", "board", "--of", "buck"],
                     ["feature", "delete", "enclosure", "board"],
                     ["part", "create", "x"], ["assembly", "move", "enclosure", "lid"],
                     ["sketch", "edit", "blank", "lid", "[]"], ["undo"], ["redo"]):
            self.assertIsNotNone(fx.ryucad_command(args), args)
        for args in (["interference", "enclosure"], ["inspect", "blank"],
                     ["envelope", "blank", "--face", "blank/b/f1", "--out", "e.json"],
                     ["import", "x.pcba.json", "--dry-run"], ["feature", "add", "--help"]):
            self.assertIsNone(fx.ryucad_command(args), args)

    def test_a_feature_add_takes_its_answered_id(self):
        lines = [self.entry(["feature", "add", "enclosure", "instance", "--of", "buck",
                             "--origin", "4,4,6"], {"feature": {"id": "pcba"}})]
        applied, envelope = fx.ryucad_fixture(lines)
        self.assertEqual(applied[0][-2:], ["--id", "pcba"])
        self.assertIsNone(envelope)

    def test_the_pcbas_folder_is_a_placeholder_and_the_envelope_is_kept(self):
        lines = [
            self.entry(["envelope", "blank", "--face", "blank/b/f7", "--keepout", "lid:top@2mm",
                        "--out", "/tmp/r/e.json"], {"document": "{}"}),
            self.entry(["import", "/tmp/r/pcba/buck.pcba.json", "--solid"], {"pcba": {}}),
            self.entry(["feature", "delete", "enclosure", "board"], {}),
            self.entry(["undo"], {}),
        ]
        applied, envelope = fx.ryucad_fixture(lines)
        self.assertEqual(applied, [["import", "{pcba}/buck.pcba.json", "--solid"]])
        self.assertEqual(envelope, ["envelope", "blank", "--face", "blank/b/f7",
                                    "--keepout", "lid:top@2mm"])

    def test_its_rust(self):
        text = fx.render_ryucad([["import", "{pcba}/buck.pcba.json"]],
                                ["envelope", "blank", "--face", "blank/b/f7"], "enclosure-1")
        self.assertIn("pub const ENVELOPE: &[&str] = &[\"envelope\", \"blank\"", text)
        self.assertIn("agent round `enclosure-1`", text)
        self.assertIn("\"{pcba}/buck.pcba.json\"", text)


class Gate(unittest.TestCase):
    """The gate's rounds (ryueda 11.F): the import's writes and the source."""

    base = os.path.join(os.sep, "r", "gate-kicad-1", "project")

    def test_import_and_footprint_writes_are_found(self):
        for args, cmd in (
            (["import", "design", "../source/a.kicad_pro", "--name", "a"], ("import", "design")),
            (["import", "update", "a", "--take", "source"], ("import", "update")),
            (["libcomp", "edit", "c", "--footprint", "f1", "--footprint", "f2"],
             ("libcomp", "edit")),
            (["component", "edit", "b/c", "--footprint", "f2"], ("component", "edit")),
            # gate-kicad-1 made C4's 0805 as a library component of its own.
            (["libcomp", "create", "C 100nF 0805", "--id", "c_0805", "--symbol", "device_c",
              "--prefix", "C", "--footprint", "f2"], ("libcomp", "create")),
        ):
            self.assertEqual(fx.command(args), cmd, args)

    def test_import_reads_are_not_writes(self):
        for args in (["import", "check", "a"], ["import", "list"], ["import", "show", "a"],
                     ["component", "show", "b/c"], ["libcomp", "show", "c"],
                     ["import", "design", "--help"]):
            self.assertIsNone(fx.command(args), args)

    def test_the_source_is_named_by_its_placeholder(self):
        source = os.path.join(os.sep, "r", "gate-kicad-1", "source")
        for path, want in (("../source/a.kicad_pro", "{source}/a.kicad_pro"),
                           (os.path.join(source, "sub", "a.kicad_pro"), "{source}/sub/a.kicad_pro"),
                           ("../source", "{source}")):
            calls = [call(["import", "design", path, "--name", "a"], result={"boards": ["bb"]})]
            applied, _ = fx.fixture(calls, self.base)
            self.assertEqual(applied[0][1], ["import", "design", want, "--name", "a"], path)

    def test_a_libcomp_create_is_kept_with_its_id(self):
        create = ["libcomp", "create", "C 100nF 0805", "--id", "c_0805", "--symbol", "device_c",
                  "--prefix", "C", "--value", "100nF", "--footprint", "f2"]
        edit = ["component", "edit", "b/c", "--of", "c_0805"]
        applied, other = fx.fixture([call(create), call(edit)], self.base)
        self.assertEqual([a for _, a in applied], [create, edit])
        self.assertEqual(other, [])

    def test_a_source_outside_its_folder_is_refused(self):
        calls = [call(["import", "design", "/elsewhere/a.kicad_pro"])]
        with self.assertRaises(SystemExit):
            fx.fixture(calls, self.base)

    def test_a_gate_fixture_names_no_board(self):
        applied = [(("import", "design"), ["import", "design", "{source}/a.kicad_pro"]),
                   (("component", "edit"), ["component", "edit", "b/c", "--footprint", "f"])]
        for circuit, part in (("gate-kicad", "C4"), ("gate-altium", "C8")):
            text = fx.render(applied, "gate-1", circuit)
            self.assertNotIn("pub const BOARD", text)
            self.assertIn('"{source}/a.kicad_pro"', text)
            self.assertIn("agent round `gate-1`", text)
            self.assertIn("`{source}`", text)
            self.assertIn(f"{part} is 0805", text)



class Stage17(unittest.TestCase):
    def test_stage_17_writes_are_found(self):
        for args, cmd in (
            (["board", "fanout", "b", "U3"], ("board", "fanout")),
            (["board", "fanout", "b", "--net", "rail:gnd", "--via-in-pad", "U3/57"],
             ("board", "fanout")),
            (["board", "unroute", "b", "C4", "track/k3"], ("board", "unroute")),
            (["board", "swap", "b", "C4", "--footprint", "c_0805"], ("board", "swap")),
        ):
            self.assertEqual(fx.command(args), cmd, args)

    def test_stage_17_reads_are_not_writes(self):
        for args in (
            ["board", "route", "b", "--net", "sda", "--from", "U1/1", "--to", "R1/1",
             "--candidates", "3"],
            ["board", "route", "b", "--ops",
             '{"net":"sda","from":"U1/1","to":"R1/1","candidates":2}'],
            ["board", "find-site", "b", "--via", "--net", "gnd", "--for", "U3/57"],
            ["board", "find-site", "b", "--part", "J11", "--near", "16,7", "--count", "8"],
            ["board", "near", "b", "U3/53", "--within", "1mm", "--kind", "hole"],
            ["board", "overlaps", "b", "--kind", "via-pad"],
            ["board", "describe", "b", "--ref", "U3"],
        ):
            self.assertIsNone(fx.command(args), args)

    def test_a_searched_route_is_still_a_write(self):
        args = ["board", "route", "b", "--net", "sda", "--from", "U1/1", "--to", "R1/1",
                "--search", "auto"]
        self.assertEqual(fx.command(args), ("board", "route"))

    def test_a_fanout_is_pinned_and_its_ids_renamed(self):
        fan = ["board", "fanout", "b", "U3"]
        answer = {"result": {"fanned": [
            {"pad": "U3/57", "via": {"id": "q7"}, "stub": None},
            {"pad": "U3/1", "via": {"id": "z2"}, "stub": {"tracks": ["x9", "y4"]}},
        ], "left": []}}
        route = ["board", "route", "b", "--net", "gnd", "--from", "via/z2", "--to", "track/y4"]
        calls = [json.dumps({"args": fan, "exit": 0, "answer": answer}),
                 json.dumps({"args": route, "exit": 0, "answer": {"result": {"tracks": []}}}),
                 json.dumps({"args": ["board", "unroute", "b", "track/x9"], "exit": 0,
                             "answer": {"result": {}}})]
        applied, _ = fx.fixture(calls)
        self.assertEqual(applied[0][1], fan + ["--id", "f1"])
        self.assertEqual(applied[1][1][:8], ["board", "route", "b", "--net", "gnd", "--from",
                                             "via/f1-u3-1-v0", "--to"])
        self.assertEqual(applied[1][1][8], "track/f1-u3-1-1")
        self.assertEqual(applied[2][1], ["board", "unroute", "b", "track/f1-u3-1-0"])

    def test_a_fanouts_own_id_is_kept(self):
        fan = ["board", "fanout", "b", "U1", "--id", "mine"]
        answer = {"result": {"fanned": [{"pad": "U1/4", "via": {"id": "a"},
                                         "stub": {"tracks": ["b"]}}]}}
        calls = [json.dumps({"args": fan, "exit": 0, "answer": answer}),
                 json.dumps({"args": ["board", "via", "move", "b", "a", "--to", "1,1"],
                             "exit": 0, "answer": {"result": {}}})]
        applied, _ = fx.fixture(calls)
        self.assertEqual(applied[0][1], fan)
        self.assertEqual(applied[1][1], ["board", "via", "move", "b", "mine-u1-4-v0", "--to",
                                         "1,1"])

    def test_a_brief_fanout_is_refused(self):
        calls = [json.dumps({"args": ["board", "fanout", "b", "U1"], "exit": 0,
                             "answer": {"result": {"fanned": 2}}})]
        with self.assertRaises(SystemExit):
            fx.fixture(calls)

    def test_the_searched_header_takes_the_rp2040s_board(self):
        applied = [(("board", "fanout"), ["board", "fanout", "pico", "U3", "--id", "f1"])]
        text = fx.render(applied, "rp2040-searched-1", "rp2040-searched")
        self.assertIn("pub use super::rp2040_board::BOARD;", text)
        self.assertNotIn("pub const BOARD", text)
        self.assertIn("agent round `rp2040-searched-1`", text)
        self.assertIn("tag_connect_placed", text)


def rect(x0, y0, x1, y1):
    return [[[x0, y0], [x1, y0], [x1, y1], [x0, y1]]]


def track(a, b, w):
    """A track's outline from `a` to `b`: two sides and two round ends."""
    d = math.atan2(b[1] - a[1], b[0] - a[0])
    arc = lambda c, start: [[c[0] + w / 2 * math.cos(start + math.pi * i / 16),
                             c[1] + w / 2 * math.sin(start + math.pi * i / 16)]
                            for i in range(17)]
    return [arc(b, d - math.pi / 2) + arc(a, d + math.pi / 2)]


class Outside(unittest.TestCase):
    """Two pads 4 mm apart, a third between them of a part of its own."""

    def said(self, *owners):
        pads = [("R1/1", "a", 0), ("R1/2", "b", 4_000_000)]
        scene = {"copper": ["copper.top", "copper.in1", "copper.bottom"], "owners": [
            {"kind": "pad", "net": net, "ref": "b:" + name, "layers": {
                "copper.top": [rect(x - 500_000, -500_000, x + 500_000, 500_000)]}}
            for name, net, x in pads]}
        for kind, name, net, layer, poly in owners:
            scene["owners"].append({"kind": kind, "net": net, "ref": "b:" + name,
                                    "layers": {layer: [poly]}})
        return [" ".join(s) for s in oc.Board(scene).check()]

    def test_a_via_by_a_pad_of_its_net(self):
        via = lambda x, net="a": ("via", "v", net, "copper.top",
                                  rect(x, -100_000, x + 200_000, 100_000))
        self.assertEqual(self.said(via(600_000)), ["via-pad v R1/1"])
        self.assertEqual(self.said(via(400_000)), ["via-pad v R1/1"])
        self.assertEqual(self.said(via(760_000)), [])
        # At the limit, as the scene draws a round: a corner 122 nm outside.
        self.assertEqual(self.said(via(749_878)), [])
        self.assertEqual(self.said(via(748_000)), ["via-pad v R1/1"])
        self.assertEqual(self.said(via(600_000, "c")), [])

    def test_a_tracks_ends(self):
        t = lambda a, b: ("track", "t", "a", "copper.top", track(a, b, 200_000))
        self.assertEqual(self.said(t((0, 0), (0, 2_000_000))), ["open-end t"])
        self.assertEqual(self.said(t((0, 0), (0, 2_000_000)),
                                   ("via", "v", "a", "copper.top",
                                    rect(-300_000, 1_800_000, 300_000, 2_300_000))), [])
        # Slantwise at the corner, and through a side.
        end = ("via", "v", "a", "copper.top", rect(-3_300_000, -3_300_000, -1_700_000, -700_000))
        self.assertEqual(self.said(t((0, 0), (-2_000_000, -2_000_000)), end),
                         ["corner-entry t R1/1"])
        self.assertEqual(self.said(t((-200_000, 200_000), (-2_000_000, -1_600_000)), end), [])

    def test_a_track_between_pins(self):
        joined = [("via", n, "c", "copper.top", rect(1_800_000, y, 2_200_000, y + 400_000))
                  for n, y in (("v1", -2_200_000), ("v2", 1_800_000))]
        t = ("track", "t", "c", "copper.top", track((2_000_000, -2e6), (2_000_000, 2e6), 2e5))
        self.assertEqual(self.said(t, *joined), ["between-pins t R1"])

    def test_a_track_over_a_split(self):
        ends = [("via", n, "c", "copper.top", rect(x, 2_800_000, x + 400_000, 3_200_000))
                for n, x in (("v1", -200_000), ("v2", 3_800_000))]
        t = ("track", "t", "c", "copper.top", track((0, 3e6), (4e6, 3e6), 2e5))
        half = lambda name, net, x: ("pour", name, net, "copper.in1",
                                     rect(x, 0, x + 2_900_000, 5_000_000))
        self.assertEqual(self.said(t, *ends, half("p", "x", -1_000_000), half("q", "x", 2_000_000)),
                         [])
        self.assertEqual(self.said(t, *ends, half("p", "x", -1_000_000), half("q", "y", 2_000_000)),
                         ["over-split t"])


if __name__ == "__main__":
    unittest.main()
