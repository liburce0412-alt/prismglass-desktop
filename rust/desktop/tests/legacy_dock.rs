#[path = "../src/dock.rs"]
mod dock;

use dock::{Edge, Layout, Rect};

#[test]
#[ignore = "Run CompareDock.ps1 to capture matching inputs with native Rainmeter"]
fn native_lua_and_rust_match_bottom_dock() {
    let path = std::env::var_os("PRISMGLASS_DOCK_REFERENCE").expect("native Lua reference path");
    let captured = std::fs::read_to_string(path).expect("legacy Lua capture");
    let mut rows = captured.lines();
    let mut count = 0;
    for input in include_str!("dock-cases.tsv").lines() {
        let fields: Vec<_> = input.split('\t').collect();
        let number = |index: usize| fields[index].parse::<f64>().unwrap();
        let left = number(1);
        let top = number(2);
        let work = Rect {
            left,
            top,
            right: left + number(3),
            bottom: top + number(4),
        };
        let pinned: Vec<_> = fields[8].bytes().map(|byte| byte == b'1').collect();
        let layout = Layout::new(
            work,
            Edge::Bottom,
            number(5) as u32,
            number(6) as u32,
            number(7) as u32,
            &pinned,
            fields[9] == "1",
        )
        .unwrap();
        let window = layout.window;
        for (i, slot) in layout.slots(None, 0.).iter().enumerate() {
            let line = rows.next().unwrap();
            let mut fields_out = line.split('\t');
            assert_eq!(fields_out.next(), Some(fields[0]));
            assert_eq!(fields_out.next().unwrap().parse::<usize>().unwrap(), i + 1);
            let rect = slot.icon;
            let expected = [
                window.left,
                window.top,
                window.right,
                window.bottom,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                slot.hit.left,
                slot.hit.right,
            ];
            for (column, (old, new)) in fields_out.zip(expected).enumerate() {
                let old = old.parse::<f64>().unwrap();
                assert!(
                    (old - new).abs() < 0.000_1,
                    "{} slot {} column {} legacy={} Rust={}",
                    fields[0],
                    i + 1,
                    column,
                    old,
                    new
                );
            }
            count += 1;
        }
    }
    assert_eq!(rows.next(), Some("DONE"));
    assert!(rows.next().is_none());
    println!("Matched {count} bottom Dock slots including frame, rendered icon, and hit bounds.");
}
