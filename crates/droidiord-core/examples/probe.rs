//! Runs the adb-only device readers against a real device or an emulator:
//!
//! ```text
//! cargo run -p droidiord-core --example probe -- <serial> [dir]
//! ```

use droidiord_core::{files, media, notifications, quick, tasks};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let serial = args.first().ok_or("usage: probe <serial> [dir]")?;
    let dir = args.get(1).map(String::as_str).unwrap_or("/sdcard");

    for e in files::list_dir(serial, dir).await? {
        println!("file: {:?} {} {} bytes {}", e.kind, e.name, e.size, e.modified);
    }
    for n in notifications::list(serial).await? {
        println!("notification: [{}] {} | {} | ongoing={}", n.package, n.title, n.text, n.ongoing);
    }
    println!("media: {:?}", media::now_playing(serial).await?);
    println!("quick: {:?}", quick::read(serial).await?);
    let icons = droidiord_core::helper::fetch_icons(serial).await?;
    println!("icons: {} in {}", icons.len(), droidiord_core::helper::icons_dir(serial).display());
    let apps = droidiord_core::apps::list_installed(serial, true).await?;
    let labels = droidiord_core::helper::cached_labels(serial);
    let named: Vec<_> =
        apps.iter().filter(|a| labels.contains_key(&a.package_name)).map(|a| a.label.as_str()).collect();
    println!("apps: {} ({} named by the phone): {named:?}", apps.len(), named.len());
    let out = droidiord_core::device::run_shell(serial, "dumpsys activity activities").await?;
    for t in tasks::parse(&out) {
        println!("task: display {} #{} {}", t.display_id, t.task_id, t.activity);
    }
    Ok(())
}
