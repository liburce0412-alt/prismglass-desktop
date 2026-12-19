use anyhow::{ensure, Context, Result};
use prismglass_display::{
    active_targets, backlight_target, is_independent_internal, read_backlight, set_backlight,
    BacklightProtocol, DisplayTarget,
};
use std::{env, thread, time::Duration};

fn wait_for(target: &DisplayTarget, value: u8) -> Result<u8> {
    let mut actual = read_backlight(target)?.value;
    for delay in [100, 200, 400] {
        if actual == value {
            break;
        }
        thread::sleep(Duration::from_millis(delay));
        actual = read_backlight(target)?.value;
    }
    Ok(actual)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let targets = active_targets()?;
    if args.is_empty() {
        for target in targets.iter().filter(|target| target.physical) {
            match read_backlight(target) {
                Ok(level) => println!(
                    "{} · {}% · {}",
                    target.name,
                    level.value,
                    level.protocol.label()
                ),
                Err(error) => println!("{} · {error}", target.name),
            }
        }
        return Ok(());
    }
    let internal = || {
        let mut selected = targets.iter().filter(|target| {
            target.integrated && is_independent_internal(&target.source, &targets)
        });
        let target = selected.next().context("No independent internal panel")?;
        ensure!(selected.next().is_none(), "Multiple internal panels");
        Ok(target)
    };
    let (target, expected) = match args.as_slice() {
        [option] if option == "--internal" => {
            let target = internal()?;
            let reading = read_backlight(target)?;
            ensure!(reading.protocol == BacklightProtocol::Wmi, "No internal WMI backlight");
            println!("{} · {} · {}%", target.source, reading.protocol.label(), reading.value);
            return Ok(());
        }
        [option, expected] if option == "--round-trip-internal" => (internal()?, expected),
        [option, name, expected] if option == "--round-trip" => {
            let mut matched = targets.iter().filter(|target| {
                target.physical && !target.integrated && target.name == *name
            });
            let target = matched.next().context("External target not present")?;
            ensure!(matched.next().is_none(), "Ambiguous external target");
            (target, expected)
        }
        _ => anyhow::bail!(
            "Use --internal, --round-trip-internal <expected starting percent>, or --round-trip <external display name> <expected starting percent>"
        ),
    };
    let expected: u8 = expected.parse()?;
    ensure!(
        backlight_target(&target.source)? == *target,
        "Display changed"
    );
    let start = read_backlight(target)?;
    ensure!(
        !target.integrated || start.protocol == BacklightProtocol::Wmi,
        "No internal WMI backlight"
    );
    ensure!(
        start.value == expected && expected <= 100,
        "Starting brightness does not match the approved test value"
    );
    let step = if expected == 0 { 1 } else { expected - 1 };
    let label = if target.name.is_empty() {
        &target.source
    } else {
        &target.name
    };
    println!(
        "{label} · {} · original={expected} · requested={step}",
        start.protocol.label()
    );
    let change = set_backlight(target, step, || Ok(())).and_then(|_| wait_for(target, step));
    println!("step readback={change:?}");
    // A failed device reply can still mean the hardware applied the request.
    let mut restored = None;
    for _ in 0..3 {
        let result =
            set_backlight(target, expected, || Ok(())).and_then(|_| wait_for(target, expected));
        if matches!(result, Ok(value) if value == expected) {
            restored = Some(expected);
            break;
        }
        eprintln!("restoration readback={result:?}");
        thread::sleep(Duration::from_millis(200));
    }
    ensure!(
        restored == Some(expected),
        "Check physical brightness on {label}: could not confirm restoration to {expected}"
    );
    println!("restored={expected}");
    let actual = change?;
    ensure!(
        actual == step,
        "Requested {step}%, read back {actual}% in the current mode"
    );
    Ok(())
}
