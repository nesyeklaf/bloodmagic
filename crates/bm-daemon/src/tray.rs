use std::sync::Arc;

use anyhow::Result;

use crate::state::AppState;

/// Procedurally generate a 32x32 crimson blood-drop RGBA icon for the system tray.
#[allow(dead_code)]
fn blood_drop_rgba() -> (Vec<u8>, u32, u32) {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let fx = (x as f32 - 15.5) / 14.0;
            let fy = (y as f32 - 17.5) / 14.0;
            // Teardrop SDF approximation
            let inside = if fy < 0.0 {
                let width = ((1.0 + fy) * 0.72).max(0.0);
                fx.abs() <= width && fy >= -1.0
            } else {
                fx * fx + fy * fy <= 0.72 * 0.72
            };
            let idx = ((y * size + x) * 4) as usize;
            if inside {
                // Crimson gradient with subtle specular highlight
                let highlight = ((fx + 0.25).powi(2) + (fy - 0.15).powi(2)).sqrt() < 0.22;
                rgba[idx] = if highlight { 251 } else { 225 };
                rgba[idx + 1] = if highlight { 113 } else { 29 };
                rgba[idx + 2] = if highlight { 133 } else { 72 };
                rgba[idx + 3] = 255;
            }
        }
    }
    (rgba, size, size)
}

#[cfg(target_os = "windows")]
pub fn run_tray_loop(port: u16, state: Arc<AppState>, rt: tokio::runtime::Handle) -> Result<()> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{Icon, TrayIconBuilder};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, PostQuitMessage, TranslateMessage, MSG,
    };

    let (rgba, w, h) = blood_drop_rgba();
    let icon = Icon::from_rgba(rgba, w, h)?;

    let menu = Menu::new();
    let item_open = MenuItem::new("Open Bloodmagic Dashboard", true, None);
    let item_sync = MenuItem::new("Scan Logs & Poll Quotas", true, None);
    let item_quit = MenuItem::new("Quit Bloodmagic", true, None);
    menu.append(&item_open)?;
    menu.append(&item_sync)?;
    menu.append(&item_quit)?;

    let open_id = item_open.id().clone();
    let sync_id = item_sync.id().clone();
    let quit_id = item_quit.id().clone();

    let _tray = TrayIconBuilder::new()
        .with_tooltip(format!("Bloodmagic — http://127.0.0.1:{port}"))
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .build()?;

    let url = format!("http://127.0.0.1:{port}");
    std::thread::spawn(move || {
        let rx = MenuEvent::receiver();
        while let Ok(ev) = rx.recv() {
            if ev.id == open_id {
                let _ = open::that(&url);
            } else if ev.id == sync_id {
                let st = state.clone();
                rt.spawn(async move {
                    let _ = st.scan_local_logs();
                    let _ = st.poll_quotas().await;
                });
            } else if ev.id == quit_id {
                unsafe {
                    PostQuitMessage(0);
                }
                std::process::exit(0);
            }
        }
    });

    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn run_tray_loop(port: u16, state: Arc<AppState>, rt: tokio::runtime::Handle) -> Result<()> {
    use ksni::TrayService;

    struct BloodmagicTray {
        port: u16,
        state: Arc<AppState>,
        rt: tokio::runtime::Handle,
    }

    impl ksni::Tray for BloodmagicTray {
        fn id(&self) -> String {
            "bloodmagic".into()
        }
        fn title(&self) -> String {
            "Bloodmagic".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let (rgba, w, h) = blood_drop_rgba();
            // ksni expects ARGB32 big-endian
            let mut argb = Vec::with_capacity(rgba.len());
            for chunk in rgba.chunks_exact(4) {
                argb.push(chunk[3]);
                argb.push(chunk[0]);
                argb.push(chunk[1]);
                argb.push(chunk[2]);
            }
            vec![ksni::Icon {
                width: w as i32,
                height: h as i32,
                data: argb,
            }]
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::*;
            vec![
                StandardItem {
                    label: "Open Bloodmagic Dashboard".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = open::that(format!("http://127.0.0.1:{}", this.port));
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Scan Logs & Poll Quotas".into(),
                    activate: Box::new(|this: &mut Self| {
                        let st = this.state.clone();
                        this.rt.spawn(async move {
                            let _ = st.scan_local_logs();
                            let _ = st.poll_quotas().await;
                        });
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Quit Bloodmagic".into(),
                    activate: Box::new(|_| std::process::exit(0)),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    let service = TrayService::new(BloodmagicTray { port, state, rt });
    service.run();
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn run_tray_loop(port: u16, _state: Arc<AppState>, _rt: tokio::runtime::Handle) -> Result<()> {
    println!("System tray is only implemented for Windows & Linux. Open http://127.0.0.1:{port}");
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
