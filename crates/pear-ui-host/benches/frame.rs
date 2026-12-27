//! cargo bench -p pear-ui-host --bench frame -- 1000 240
//! Measures process CPU for session calls, commit, layout, tick and scene creation;
//! no GPU presentation. One retained label changes per frame in a clipped column.
//! Without numbers, a debug build does a short run to show that the workload works.
use pear_ui_host::model::{Flags, Kind, NodeSpec, Role, Style};
use pear_ui_host::process_cpu_time;
use pear_ui_host::session::{Pass, Session};
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn node(kind: Kind, text: String, style: Arc<Style>) -> NodeSpec {
    NodeSpec {
        id: 0,
        kind,
        role: Role::Text,
        flags: Flags::default(),
        level: 0,
        text: text.into(),
        label: "".into(),
        description: "".into(),
        hint: "".into(),
        style,
        range: Default::default(),
        paint: Default::default(),
        children: Vec::new(),
    }
}

fn build(session: &mut Session, nodes: &[NodeSpec], column: &NodeSpec) -> Result<(), String> {
    assert_eq!(session.pass()?, Pass::Build);
    let slot = session.slot(1)?;
    for (i, node) in nodes.iter().enumerate() {
        session.push(2, i as u64)?;
        session.node(1, node.clone(), 0)?;
        session.pop()?;
    }
    session.end_slot()?;
    session.node(2, column.clone(), slot)?;
    assert_eq!(session.pass()?, Pass::Done);
    let scene = session.scene().ok_or("commit did not produce a scene")?;
    assert!(!scene.items.is_empty());
    black_box(scene);
    Ok(())
}

fn percentile(samples: &[Duration], percentile: usize) -> f64 {
    samples[(samples.len() - 1) * percentile / 100].as_secs_f64() * 1000.
}

fn main() -> Result<(), String> {
    // Cargo adds `--bench`.
    let mut args = std::env::args().skip(1).filter(|arg| !arg.starts_with('-'));
    let mut number = |default| match args.next() {
        Some(arg) => arg.parse::<usize>().map_err(|e| format!("{arg}: {e}")),
        None => Ok(default),
    };
    let short = cfg!(debug_assertions);
    let widgets = number(if short { 100 } else { 1000 })?;
    let frames = number(if short { 20 } else { 240 })?;
    if widgets == 0 || widgets > 60_000 || frames < 20 {
        return Err("use 1..60000 widgets and at least 20 measured frames".into());
    }
    let mut session = Session::headless(960., 720.)?;
    let style = Arc::new(Style {
        width: Some(800.),
        height: Some(24.),
        ..Default::default()
    });
    let mut nodes: Vec<_> = (0..widgets)
        .map(|i| node(Kind::Text, format!("Entry {i:05} 0"), style.clone()))
        .collect();
    let column = node(
        Kind::Column,
        String::new(),
        Arc::new(Style {
            gap: Some(2.),
            padding_x: Some(16.),
            padding_y: Some(16.),
            ..Default::default()
        }),
    );
    let mut samples = Vec::with_capacity(frames);
    let wall = Instant::now();
    for frame in 0..frames + 30 {
        let cpu = process_cpu_time()?;
        let index = frame % widgets;
        nodes[index].text = format!("Entry {index:05} {}", frame / widgets + 1).into();
        build(&mut session, &nodes, &column)?;
        let elapsed = process_cpu_time()?.saturating_sub(cpu);
        if frame >= 30 {
            samples.push(elapsed);
        }
    }
    samples.sort_unstable();
    println!(
        "widgets={widgets} frames={frames} warmup=30 cpu_p50_ms={:.3} cpu_p95_ms={:.3} total_wall_s={:.3}",
        percentile(&samples, 50),
        percentile(&samples, 95),
        wall.elapsed().as_secs_f64()
    );
    Ok(())
}
