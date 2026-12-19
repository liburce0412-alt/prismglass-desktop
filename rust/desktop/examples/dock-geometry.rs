#[allow(dead_code)]
#[path = "../src/dock.rs"]
mod dock;

use dock::{Edge, Layout, Rect};
use std::io::{self, Read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    if input.trim().is_empty() {
        return Ok(());
    }
    let fields: Vec<_> = input.trim().split('\t').collect();
    let [
        name,
        left,
        top,
        width,
        height,
        dpi,
        margin,
        size,
        pins,
        trash,
    ] = fields[..]
    else {
        return Err("invalid Dock fixture".into());
    };
    let (left, top) = (left.parse::<f64>()?, top.parse::<f64>()?);
    let bounds = Rect {
        left,
        top,
        right: left + width.parse::<f64>()?,
        bottom: top + height.parse::<f64>()?,
    };
    let pins: Vec<bool> = pins.bytes().map(|b| b == b'1').collect();
    let layout = Layout::new(
        bounds,
        Edge::Bottom,
        dpi.parse()?,
        margin.parse()?,
        size.parse()?,
        &pins,
        trash == "1",
    )
    .ok_or("unusable fixture display")?;
    let w = layout.window;
    for (index, slot) in layout.slots(None, 0.).iter().enumerate() {
        let r = slot.icon;
        print!("{name}\t{}", index + 1);
        for n in [
            w.left,
            w.top,
            w.right,
            w.bottom,
            r.left,
            r.top,
            r.right,
            r.bottom,
            slot.hit.left,
            slot.hit.right,
        ] {
            print!("\t{n:.8}");
        }
        println!();
    }
    Ok(())
}
