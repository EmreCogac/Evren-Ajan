# Sürüm nasıl çıkarılır?

Evren Ajan **resmi bir ürün değildir**. Sürümü her zaman bir insan yayımlar.

## Adımlar

1. Sürüm numarasını (`1.2.3` biçimi) her yerde aynı yap: `crates/*/Cargo.toml`,
   `app/src-tauri/Cargo.toml`, `app/src-tauri/tauri.conf.json`, `app/package.json`,
   `app/package-lock.json`, `Cargo.lock`. Numaralar farklıysa derleme durur.
2. Değişikliği `main`'e al ve CI'ın yeşil olduğunu gör.
3. `git tag v1.2.3` ve `git push origin v1.2.3`.
4. "Release" iş akışı derler, kurulum testlerini yapar ve **taslak** bir sürüm oluşturur.
5. Taslaktaki dosyaları ve `SHA256SUMS` listesini kontrol et, sonra GitHub'da elle yayımla.

Deneme için iş akışını elle çalıştır (Actions → Release → Run workflow). Elle çalıştırma sürüm
oluşturmaz, yalnızca dosyaları saklar.

## Çıkan dosyalar

- Windows: `.msi` (arayüz ve komut satırı aracı) ve komut satırı aracı için `.zip`.
- Linux: `.deb` (arayüz ve komut satırı aracı) ve komut satırı aracı için `.tar.gz`.
- `SHA256SUMS`: tüm dosyaların özetleri.

Kurulum dosyaları yalnızca varsayılan özelliklerle derlenir (Açık Mod dahil değildir).
Bağımlılıkların lisans metinleri paketlerin içindedir (`THIRD-PARTY-LICENSES.txt`).

## BT birimleri için

- **WebView2:** MSI hiçbir şey indirmez ve WebView2 kurmaz. Windows 11'de hazır gelir. Eksikse
  [Microsoft'un çevrimdışı kurucusunu](https://developer.microsoft.com/microsoft-edge/webview2/)
  önceden kur. Eksikken uygulama Türkçe bir uyarı gösterip kapanır.
- **Yönetici ayarı:** `C:\ProgramData\evren-ajan\policy.toml` (Windows) veya
  `/etc/evren-ajan/policy.toml` (Linux). Paketler bu dosyaya sahip değildir; güncelleme, onarma ve
  kaldırma sırasında yerinde kalır.
- **Linux:** `sudo apt install ./evren-ajan-gayriresmi_1.2.3_amd64.deb`. API anahtarı işletim
  sisteminin anahtar zincirinde saklanır; bunun için `gnome-keyring` (ya da başka bir Secret
  Service) gerekir.
- **Kaldırma:** Kullanıcının kendi ayarları ve anahtar zincirindeki anahtarı silinmez.

## Desteklenen Linux sürümleri

Derleme Ubuntu 22.04'te yapılır (glibc 2.35). Pardus 23 (Debian 12, glibc 2.36) ve Pardus 25
(Debian 13, glibc 2.41) bundan yenidir. Kurulum testi `debian:12` ve `debian:13` kapsayıcılarında
yapılır. Daha eski sürümlerde (Pardus 21) `webkit2gtk-4.1` olmadığı için çalışmaz.

## Test edilmeyenler

- Gerçek bir Pardus masaüstü (menü, simge, anahtar zinciri penceresi).
- İmzasız MSI için Windows SmartScreen uyarısı.
- WebView2 kurulu olmayan bir Windows.
