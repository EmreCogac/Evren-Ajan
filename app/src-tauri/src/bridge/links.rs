//! Opening an address in the user's own browser. The program itself fetches
//! nothing: the address goes to the system as one argument, without a shell.

use std::sync::Arc;

use tauri::Url;

use super::{Bridge, CommandError, blocking};

/// The platform's website, on the same domain as the API.
pub(super) const PORTAL: &str = "https://evren.ssyz.org.tr";

const MAX_ADDRESS_BYTES: usize = 2048;

fn check_address(text: &str) -> Option<Url> {
    // The parser would silently drop some of these.
    if text.len() > MAX_ADDRESS_BYTES || text.chars().any(|c| c.is_control() || c == ' ') {
        return None;
    }
    let url = Url::parse(text).ok()?;
    let plain = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none();
    plain.then_some(url)
}

impl Bridge {
    pub async fn link_open(&self, url: &str) -> Result<(), CommandError> {
        let url = check_address(url).ok_or_else(|| {
            CommandError::new(
                "refused",
                "Bu bağlantı açılmadı. Yalnızca http ve https ile başlayan, içinde kullanıcı adı \
                 olmayan adresler açılır.",
            )
        })?;
        self.browse(url.into()).await
    }

    pub async fn portal_open(&self) -> Result<(), CommandError> {
        self.browse(PORTAL.to_owned()).await
    }

    async fn browse(&self, address: String) -> Result<(), CommandError> {
        let open = Arc::clone(&self.host.open);
        blocking(move || open(&address)).await?.map_err(|_| {
            CommandError::new(
                "unexpected",
                "Tarayıcı açılamadı. Adresi kopyalayıp tarayıcına yapıştır.",
            )
        })
    }
}

#[cfg(test)]
mod tests;
