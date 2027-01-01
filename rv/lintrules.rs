    #[test]
    fn rv_random_typing() {
        let mut x = 7u64;
        let mut r = |n: u64| { x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (x >> 33) % n };
        let (mut saved, mut none) = (0, 0);
        for _ in 0..250 {
            let mut h = harness(&[rule(0, "on"), rule(1, "on")]);
            h.get_by_label("Weight of org:r0").click();
            h.run_steps(3);
            // everything is selected at first: the first key replaces it
            let (mut text, mut first) = ("3".to_owned(), true);
            let mut keys = String::new();
            for _ in 0..1 + r(6) {
                match r(10) {
                    0..=5 => { let c = (b'0' + r(10) as u8) as char; if first { text.clear(); } text.push(c); keys.push(c); h.event(egui::Event::Text(c.to_string())); }
                    6 => { if first { text.clear(); } text.push('-'); keys.push('-'); h.event(egui::Event::Text("-".into())); }
                    _ => { if first { text.clear(); } else { text.pop(); } keys.push('<'); h.key_press(egui::Key::Backspace); }
                }
                first = false;
                h.run_steps(2);
            }
            let want = text.parse::<f64>().ok().map(|v| v.clamp(0.0, 100.0) as i64).filter(|v| *v != 3);
            let how = r(4);
            match how { 0 => h.key_press(egui::Key::Enter), 1 => h.key_press(egui::Key::Tab), 2 => h.get_by_label("Weight of org:r1").click(), _ => h.state_mut().4 = false }
            h.run_steps(4);
            let want: Vec<(String, i64)> = want.into_iter().map(|v| ("org:r0".to_owned(), v)).collect();
            if weights(&h) != want { println!("RV DIFFERS keys {keys:?} text {text:?} way {how}: {:?} not {want:?}", weights(&h)); }
            if want.is_empty() { none += 1 } else { saved += 1 }
        }
        println!("RV typing: 250 done, {saved} to be saved, {none} not");
    }
}
