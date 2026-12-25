//! Says why the app cannot open. A release build on Windows has no console, so
//! without this it would just close.

#[cfg(windows)]
pub const CANNOT_OPEN: &str = "Evren Ajan açılamadı.\n\n\
    Büyük olasılıkla bu bilgisayarda \"Microsoft Edge WebView2 Runtime\" eksik ya da bozuk.\n\n\
    Bilgi işlem (BT) biriminden bunu kurmasını iste, sonra uygulamayı yeniden aç.";

#[cfg(not(windows))]
pub const CANNOT_OPEN: &str = "Evren Ajan açılamadı.\n\n\
    Büyük olasılıkla bu bilgisayarda \"WebKitGTK 4.1\" (Pardus ve Debian'da \
    libwebkit2gtk-4.1-0 paketi) eksik ya da bozuk.\n\n\
    Bilgi işlem (BT) biriminden bunu kurmasını iste, sonra uygulamayı yeniden aç.";

/// Shows the message and ends the program. Nothing is downloaded or opened.
pub fn fail() -> ! {
    eprintln!("{CANNOT_OPEN}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Evren Ajan")
        .set_description(CANNOT_OPEN)
        .show();
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_what_to_install_and_whom_to_ask() {
        let component = if cfg!(windows) {
            "WebView2"
        } else {
            "WebKitGTK"
        };
        for part in [component, "BT", "kurmasını iste"] {
            assert!(CANNOT_OPEN.contains(part), "{part}");
        }
        assert!(!CANNOT_OPEN.contains("http"));
    }
}
