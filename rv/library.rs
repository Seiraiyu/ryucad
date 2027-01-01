
#[cfg(test)]
mod rv {
    #![allow(warnings)]
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;
    type State = (Window, KEPT, f32);
    fn tile(n: usize) -> Harness<'static, State> {
        let mut w = Window::for_test_as("me");
        w.library.listed(&json!({"libraries": [{"alias": "self", "revision": "s1", "libcomps": n, "symbols": 0, "footprints": 0}]}));
        let comps: Vec<Value> = (0..n).map(|k| json!({"id": format!("c{k}"), "reference": format!("lib/self/libcomp/c{k}"), "value": format!("part {k}"), "category": if k < n / 2 { "capacitor" } else { "resistor" }})).collect();
        (w.library).rows_of("self", Kind::Libcomp, &json!({"libcomps": comps}));
        let mut h = Harness::builder().with_size(egui::vec2(320.0, 400.0)).with_context_setup(ryu_app::fonts::install).build_ui_state(
            |ui, (w, kept, high): &mut State| { *high = egui::ScrollArea::vertical().show(ui, |ui| LISTCALL).content_size.y; },
            (w, Default::default(), 0.0));
        h.run_steps(4);
        h
    }
    fn wheel(h: &mut Harness<'_, State>, by: f32) {
        h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, by), modifiers: egui::Modifiers::NONE, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel });
        h.run_steps(40);
    }
    fn seen(h: &Harness<'_, State>, n: usize) -> Vec<(usize, f32)> {
        (0..n).filter_map(|k| Some((k, h.query_by_label(&format!("part {k}"))?.rect().center().y))).filter(|x| (20.0..380.0).contains(&x.1)).collect()
    }
    #[test]
    fn rv_scroll() {
        let n = 1000;
        let mut h = tile(n);
        println!("RV height at first {}", h.state().2);
        h.hover_at(egui::pos2(100.0, 200.0));
        h.run_steps(2);
        wheel(&mut h, -9000.0);
        println!("RV after a jump down: height {} seen {:?}", h.state().2, seen(&h, n).first());
        for (way, by) in [("up", 40.0f32), ("up", 40.0), ("up", 40.0), ("up", 40.0), ("up", 40.0), ("up", 40.0), ("down", -40.0), ("down", -40.0)] {
            let a = seen(&h, n); wheel(&mut h, by); let b = seen(&h, n);
            let moved = a.iter().find_map(|(k, y)| b.iter().find(|x| x.0 == *k).map(|x| x.1 - y));
            println!("RV wheel {way} {by}: rows moved {moved:?}; height {}", h.state().2);
        }
        for i in 0..3 { let a = seen(&h, n); h.run_steps(10); assert_eq!(a, seen(&h, n), "still with nobody scrolling"); }
    }
    #[test]
    fn rv_tab() {
        let n = 200;
        let mut h = tile(n);
        let mut got = Vec::new();
        for _ in 0..120 {
            h.key_press(egui::Key::Tab);
            h.run_steps(3);
            let l: Vec<String> = h.query_all_by(|n| n.accesskit_node().is_focused()).map(|n| n.accesskit_node().label().map(|x| x.to_string()).unwrap_or_default()).collect();
            got.push(l.join("+"));
        }
        let parts: std::collections::BTreeSet<&String> = got.iter().filter(|x| x.starts_with("part")).collect();
        println!("RV tab 120 times: {} different parts focused; {:?}", parts.len(), &got[..40]);
        println!("RV last {:?}", &got[100..]);
    }
}
