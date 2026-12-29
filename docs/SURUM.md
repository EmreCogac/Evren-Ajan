# Sürüm nasıl çıkarılır?

Evren Ajan **resmi bir ürün değildir**. Sürümü her zaman bir insan yayımlar.

## Adımlar

1. Sürüm numarasını (`1.2.3` biçimi) her yerde aynı yap: `crates/*/Cargo.toml`,
   `app/src-tauri/Cargo.toml`, `app/src-tauri/tauri.conf.json`, `app/package.json`,
   `app/package-lock.json`, `Cargo.lock`. Numaralar farklıysa derleme durur.
2. Değişikliği `main`'e al.
3. `main` üzerindeyken `git tag v1.2.3` ve `git push origin v1.2.3`.
4. "Release" iş akışı derler, birim testlerini, clippy'yi, `cargo deny`'ı ve kurulum testlerini
   çalıştırır, dosyaları imzalar ve **taslak** bir sürüm oluşturur. Etiketli commit `main`'de
   değilse ya da bir denetim geçmezse taslak oluşmaz.
5. Taslaktaki dosyaları ve `SHA256SUMS` listesini kontrol et, sonra GitHub'da elle yayımla.

Deneme için iş akışını elle çalıştır (Actions → Release → Run workflow). Elle çalıştırma sürüm
oluşturmaz, yalnızca dosyaları saklar.

## Çıkan dosyalar

- Windows: `.msi` (arayüz ve komut satırı aracı) ve komut satırı aracı için `.zip`.
- Linux: `.deb` (arayüz ve komut satırı aracı) ve komut satırı aracı için `.tar.gz`.
- İki SBOM (`.cdx.json`, CycloneDX): Windows ve Linux dosyalarının içindeki bileşenlerin listesi.
- `SHA256SUMS`: yukarıdaki tüm dosyaların özetleri.
- `evren-ajan_1.2.3_provenance.sigstore.json`: imzalı kaynak belgesi (SLSA provenance).

Kurulum dosyaları yalnızca varsayılan özelliklerle derlenir (Açık Mod dahil değildir).
Bağımlılıkların lisans metinleri paketlerin içindedir (`THIRD-PARTY-LICENSES.txt`).

## İndirdiğin dosyayı kontrol et

Dosyaları yalnızca projenin GitHub "Releases" sayfasından indir.

### 1. Dosya bozulmamış mı? (ek program gerekmez)

Windows'ta PowerShell'i aç, dosyanın olduğu klasörde şunu yaz:

```
Get-FileHash -Algorithm SHA256 .\evren-ajan-gayriresmi_1.2.3_x64.msi
```

Çıkan uzun sayı, `SHA256SUMS` dosyasında o dosyanın yanındaki sayıyla aynı olmalı (büyük/küçük
harf önemli değil). Pardus ve Debian'da, indirilen dosyalarla `SHA256SUMS` aynı klasördeyken:

```
sha256sum --check --ignore-missing SHA256SUMS
```

Bu adım yalnızca dosyanın listeyle aynı olduğunu gösterir. Listeyi kimin hazırladığını 2. adım
gösterir.

### 2. Dosya gerçekten bu projenin derlemesi mi?

[GitHub CLI](https://cli.github.com) (`gh`) gerekir; GitHub hesabı gerekmez. Güncel sürümü o
adresten kur: Debian ve Pardus depolarındaki `gh` eski olduğu için bu komutu tanımayabilir.
Dosyayı ve
`..._provenance.sigstore.json` dosyasını aynı klasöre indir. Sürüm numarasını (`1.2.3`) kendi
indirdiğin sürümle değiştirip tek satır olarak çalıştır:

```
gh attestation verify evren-ajan-gayriresmi_1.2.3_x64.msi --bundle evren-ajan_1.2.3_provenance.sigstore.json --repo EmreCogac/Evren-Ajan --signer-workflow EmreCogac/Evren-Ajan/.github/workflows/release.yml --source-ref refs/tags/v1.2.3
```

`Verification succeeded!` yazmalı. Hata verirse dosyayı kurma ve BT birimine bildir. Aynı komut
`SHA256SUMS`, SBOM, `.deb`, `.zip` ve `.tar.gz` dosyaları için de geçerlidir. Komut, imza
köklerini almak için internete bağlanır; internetsiz denetim için `gh attestation trusted-root`
komutuna bak.

Bu imza, dosyanın bu depodaki iş akışıyla o etiketten derlendiğini gösterir. Programın hatasız ya
da güvenli olduğunu göstermez ve Windows kod imzasının yerini tutmaz.

### İmzayla herkese açık olan bilgiler

İmza, herkese açık ve **silinemeyen** Sigstore kaydına yazılır. Depo adı, iş akışı dosyasının yolu,
etiket, commit numarası, derlemenin GitHub adresi ve imzalanan içeriğin özeti görünür olur. Dosya
adları ve özetleri ayrıca deponun GitHub "Attestations" sayfasında durur. Kullanıcı verisi, anahtar
ya da belge gönderilmez. Deneme çalıştırmaları imzalanmaz.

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
