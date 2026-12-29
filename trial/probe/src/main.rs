//! Throwaway AT-SPI probe for T7.7. Never merged.
#![forbid(unsafe_code)]

use atspi::proxy::{
    accessible::AccessibleProxy, action::ActionProxy, bus::BusProxy, bus::StatusProxy,
    component::ComponentProxy, editable_text::EditableTextProxy, text::TextProxy,
    value::ValueProxy,
};
use atspi::CoordType;
use std::time::{Duration, Instant};
use zbus::proxy::CacheProperties;
use zbus::{fdo::DBusProxy, names::BusName, Connection};

type R<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone)]
struct Node {
    bus: String,
    path: String,
    role: String,
    name: String,
}

macro_rules! proxy {
    ($t:ident, $c:expr, $n:expr) => {
        $t::builder($c)
            .destination($n.bus.clone())?
            .path($n.path.clone())?
            .cache_properties(CacheProperties::No)
            .build()
            .await?
    };
}

fn short(s: &str) -> String {
    let t: String = s.chars().take(50).collect();
    format!("{t:?}[{}]", s.chars().count())
}

async fn a11y() -> R<Connection> {
    let address = match std::env::var("PROBE_ADDRESS") {
        Ok(a) => a,
        Err(_) => BusProxy::new(&Connection::session().await?).await?.get_address().await?,
    };
    let timeout = std::env::var("PROBE_TIMEOUT").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let mut builder = zbus::connection::Builder::address(address.as_str())?;
    if timeout > 0 {
        builder = builder.method_timeout(Duration::from_secs(timeout));
    }
    Ok(builder.build().await?)
}

async fn children(c: &Connection, n: &Node) -> R<Vec<(String, String)>> {
    let a = proxy!(AccessibleProxy, c, n);
    Ok(a.get_children()
        .await?
        .iter()
        .map(|o| (o.name_as_str().unwrap_or("").to_string(), o.path_as_str().to_string()))
        .collect())
}

async fn node(c: &Connection, bus: String, path: String) -> R<Node> {
    let mut n = Node { bus, path, role: String::new(), name: String::new() };
    let a = proxy!(AccessibleProxy, c, n);
    n.role = a.get_role_name().await?;
    n.name = a.name().await.unwrap_or_default();
    Ok(n)
}

async fn identify(c: &Connection, bus: &str) -> String {
    let Ok(dbus) = DBusProxy::new(c).await else { return "no dbus".into() };
    let Ok(name) = BusName::try_from(bus) else { return "bad name".into() };
    let pid = match dbus.get_connection_unix_process_id(name.clone()).await {
        Ok(p) => p,
        Err(e) => return format!("pid error {e}"),
    };
    let uid = dbus.get_connection_unix_user(name).await.map(|u| u.to_string()).unwrap_or_default();
    let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|e| format!("<{e}>"));
    let cmd = std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|b| String::from_utf8_lossy(&b).replace('\0', " "))
        .unwrap_or_default();
    format!("pid={pid} uid={uid} exe={exe} cmdline={:?}", cmd.chars().take(90).collect::<String>())
}

/// Applications registered on the accessibility bus.
async fn apps(c: &Connection) -> R<Vec<Node>> {
    let root = Node {
        bus: "org.a11y.atspi.Registry".into(),
        path: "/org/a11y/atspi/accessible/root".into(),
        role: String::new(),
        name: String::new(),
    };
    let mut out = Vec::new();
    for (bus, path) in children(c, &root).await? {
        match node(c, bus.clone(), path).await {
            Ok(n) => out.push(n),
            Err(e) => println!("app {bus}: unreadable: {e} | {}", identify(c, &bus).await),
        }
    }
    Ok(out)
}

/// Depth-first walk of one application, bounded in nodes and depth.
async fn walk(c: &Connection, app: &Node, limit: usize) -> R<Vec<(usize, Node)>> {
    let mut out = Vec::new();
    let mut stack = vec![(0, app.bus.clone(), app.path.clone())];
    while let Some((depth, bus, path)) = stack.pop() {
        if out.len() >= limit {
            break;
        }
        let n = match node(c, bus.clone(), path.clone()).await {
            Ok(n) => n,
            Err(e) => {
                println!("  unreadable node {bus} {path}: {e}");
                if e.to_string().to_lowercase().contains("timed out") {
                    break;
                }
                continue;
            }
        };
        let skip = std::env::var("PROBE_SKIP").unwrap_or_default();
        if depth < 30 && !skip.split(',').any(|r| r == n.role) {
            let mut kids = children(c, &n).await.unwrap_or_default();
            // Long containers: keep the first few so that the rest of the window is still shown.
            if kids.len() > 40 {
                println!("  ({} {:?} has {} children, walking 5)", n.role, n.name, kids.len());
                kids.truncate(5);
            }
            for (b, p) in kids.into_iter().rev() {
                stack.push((depth + 1, b, p));
            }
        }
        out.push((depth, n));
    }
    Ok(out)
}

async fn describe(c: &Connection, app: &Node, n: &Node) -> R<String> {
    let a = proxy!(AccessibleProxy, c, n);
    let states = format!("{:?}", a.get_state().await?);
    let ifaces = format!("{:?}", a.get_interfaces().await?);
    let mut s = format!("{} {:?}", n.role, n.name);
    if matches!(a.get_role().await, Ok(atspi::Role::PasswordText)) {
        s += " [GetRole=PasswordText]";
    }
    if n.bus != app.bus {
        s += &format!(" !!FOREIGN bus={}", n.bus);
    }
    for (flag, tag) in [("Focused", "focused"), ("Active", "active"), ("Editable", "editable")] {
        if states.contains(flag) {
            s += &format!(" {tag}");
        }
    }
    if !states.contains("Showing") {
        s += " hidden";
    }
    for (i, tag) in [("Action", "A"), ("EditableText", "E"), ("Text", "T"), ("Value", "V"), ("Table", "Tb")] {
        let has = ifaces
            .split(|ch: char| !ch.is_alphanumeric())
            .any(|w| w == i);
        if has {
            s += &format!(" +{tag}");
        }
    }
    let has = |i: &str| ifaces.split(|ch: char| !ch.is_alphanumeric()).any(|w| w == i);
    if has("Text") {
        let t = proxy!(TextProxy, c, n);
        let count = t.character_count().await.unwrap_or(-1);
        match t.get_text(0, -1).await {
            Ok(v) if !v.is_empty() => s += &format!(" text={} count={count}", short(&v)),
            Ok(_) => s += &format!(" text=empty count={count}"),
            Err(e) => s += &format!(" text-error={e}"),
        }
    }
    if has("Value") {
        let v = proxy!(ValueProxy, c, n);
        s += &format!(" value={:?}", v.current_value().await.ok());
    }
    if has("Component") && matches!(n.role.as_str(), "frame" | "push button" | "button" | "dialog" | "alert") {
        let k = proxy!(ComponentProxy, c, n);
        s += &format!(
            " screen={:?} window={:?}",
            k.get_extents(CoordType::Screen).await.ok(),
            k.get_extents(CoordType::Window).await.ok()
        );
    }
    let desc = a.description().await.unwrap_or_default();
    if !desc.is_empty() {
        s += &format!(" desc={}", short(&desc));
    }
    Ok(s)
}

/// First node of the applications whose name or executable contains `app`.
async fn find(c: &Connection, app: &str, role: &str, name: &str) -> R<Node> {
    for a in apps(c).await? {
        let id = identify(c, &a.bus).await;
        if !(a.name.contains(app) || id.contains(app)) {
            continue;
        }
        for (_, n) in walk(c, &a, 1500).await? {
            let role_ok = role == "*" || role.split('|').any(|r| n.role == r);
            if role_ok && (name == "*" || n.name == name) {
                return Ok(n);
            }
        }
    }
    Err(format!("not found: {app} {role} {name}").into())
}

async fn press(c: &Connection, n: &Node) -> R<()> {
    let act = proxy!(ActionProxy, c, n);
    let count = act.n_actions().await?;
    let first = act.get_name(0).await.unwrap_or_default();
    let started = Instant::now();
    let r = act.do_action(0).await;
    println!("press {:?}: actions={count} first={first:?} -> {r:?} in {:?}", n.name, started.elapsed());
    Ok(())
}

async fn run(args: &[String]) -> R<()> {
    if args[0] == "enable" {
        let session = Connection::session().await?;
        let status = StatusProxy::new(&session).await?;
        println!("IsEnabled before={:?}", status.is_enabled().await);
        status.set_is_enabled(args[1] == "true").await?;
        println!("IsEnabled after={:?}", status.is_enabled().await);
        return Ok(());
    }
    if args[0] == "address" {
        let session = Connection::session().await?;
        println!("{}", BusProxy::new(&session).await?.get_address().await?);
        return Ok(());
    }
    let c = a11y().await?;
    let started = Instant::now();
    match args[0].as_str() {
        "apps" => {
            for a in apps(&c).await? {
                println!("app name={:?} bus={} {}", a.name, a.bus, identify(&c, &a.bus).await);
                for (b, p) in children(&c, &a).await.unwrap_or_default().into_iter().take(2) {
                    println!("  window {b} {p}");
                }
            }
        }
        "dump" => {
            for a in apps(&c).await? {
                let id = identify(&c, &a.bus).await;
                if args.len() > 1 && !(a.name.contains(&args[1]) || id.contains(&args[1])) {
                    continue;
                }
                println!("== app name={:?} {id}", a.name);
                let t = Instant::now();
                let nodes = walk(&c, &a, 250).await?;
                for (depth, n) in &nodes {
                    // Unnamed layout nodes add noise without information.
                    let line = describe(&c, &a, n).await.unwrap_or_else(|e| format!("{}: {e}", n.role));
                    if !(n.name.is_empty() && matches!(n.role.as_str(), "panel" | "filler")) {
                        println!("{}{line}", "  ".repeat((*depth).min(8)));
                    }
                }
                println!("== {} nodes in {:?}", nodes.len(), t.elapsed());
            }
        }
        "fields" => {
            for a in apps(&c).await? {
                let id = identify(&c, &a.bus).await;
                if !(a.name.contains(&args[1]) || id.contains(&args[1])) {
                    continue;
                }
                for (_, n) in walk(&c, &a, 250).await? {
                    let x = proxy!(AccessibleProxy, &c, n);
                    let named = ["Ad", "Parola", "Parola2", "Acik parola"].contains(&n.name.as_str());
                    if !named {
                        continue;
                    }
                    println!("field {:?} rolename={:?} GetRole={:?}", n.name, n.role, x.get_role().await);
                    println!("  states={:?}", x.get_state().await);
                    println!("  attributes={:?}", x.get_attributes().await);
                    let t = proxy!(TextProxy, &c, n);
                    let count = t.character_count().await.unwrap_or(0);
                    println!("  count={count}");
                    println!("  GetText(0,-1)={:?}", t.get_text(0, -1).await.map(|v| short(&v)));
                    println!("  GetText(0,count)={:?}", t.get_text(0, count).await.map(|v| short(&v)));
                    println!("  CharacterAtOffset(0)={:?}", t.get_character_at_offset(0).await);
                    println!("  StringAtOffset(0,word)={:?}", t.get_string_at_offset(0, atspi::Granularity::Word).await);
                    println!("  TextAtOffset(0,word)={:?}", t.get_text_at_offset(0, 1).await);
                }
            }
        }
        "count" => {
            let n = find(&c, &args[1], &args[2], "*").await?;
            let a = proxy!(AccessibleProxy, &c, n);
            let t = Instant::now();
            let declared = a.child_count().await;
            println!("{} declares {declared:?} children ({:?})", n.role, t.elapsed());
            let t = Instant::now();
            println!("GetChildren returned {:?} in {:?}", a.get_children().await.map(|v| v.len()), t.elapsed());
        }
        "roles" => {
            for a in apps(&c).await? {
                let id = identify(&c, &a.bus).await;
                if !(a.name.contains(&args[1]) || id.contains(&args[1])) {
                    continue;
                }
                let t = Instant::now();
                let nodes = walk(&c, &a, 1500).await?;
                let mut paragraphs = 0;
                for (_, n) in &nodes {
                    if n.role == "paragraph" {
                        paragraphs += 1;
                        let x = proxy!(TextProxy, &c, n);
                        if paragraphs <= 3 {
                            println!("paragraph {:?}", x.get_text(0, -1).await.map(|v| short(&v)));
                        }
                    }
                }
                println!("{} nodes, {paragraphs} paragraphs, in {:?}", nodes.len(), t.elapsed());
            }
        }
        "press" => press(&c, &find(&c, &args[1], &args[2], &args[3]).await?).await?,
        "settext" => {
            let n = find(&c, &args[1], &args[2], &args[3]).await?;
            let e = proxy!(EditableTextProxy, &c, n);
            let t = Instant::now();
            let r = e.set_text_contents(&args[4]).await;
            println!("settext {} {:?} -> {r:?} in {:?}", n.role, n.name, t.elapsed());
            tokio::time::sleep(Duration::from_millis(300)).await;
            let text = proxy!(TextProxy, &c, n);
            println!("  readback={:?}", text.get_text(0, -1).await.map(|v| short(&v)));
        }
        "inserttext" => {
            let n = find(&c, &args[1], &args[2], &args[3]).await?;
            let e = proxy!(EditableTextProxy, &c, n);
            let r = e.insert_text(0, &args[4], args[4].len() as i32).await;
            println!("inserttext {} -> {r:?}", n.role);
            tokio::time::sleep(Duration::from_millis(300)).await;
            let text = proxy!(TextProxy, &c, n);
            println!("  readback={:?}", text.get_text(0, -1).await.map(|v| short(&v)));
        }
        "focus" => {
            let n = find(&c, &args[1], &args[2], &args[3]).await?;
            let k = proxy!(ComponentProxy, &c, n);
            println!("grab_focus {} {:?} -> {:?}", n.role, n.name, k.grab_focus().await);
        }
        "stale" => {
            // Keep a reference, let another button remove the widget, then press the old reference.
            let target = find(&c, &args[1], "push button|button", &args[2]).await?;
            let remover = find(&c, &args[1], "push button|button", &args[3]).await?;
            press(&c, &remover).await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let a = proxy!(AccessibleProxy, &c, target);
            println!("stale name={:?}", a.name().await);
            println!("stale states={:?}", a.get_state().await);
            if let Err(e) = press(&c, &target).await {
                println!("stale press error: {e}");
            }
        }
        other => return Err(format!("unknown command {other}").into()),
    }
    println!("-- {} took {:?}", args[0], started.elapsed());
    Ok(())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args).await {
        println!("error: {e}");
        std::process::exit(1);
    }
}
