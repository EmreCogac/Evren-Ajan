# PLAN.md — Evren AI Ajan (Gayriresmi)

Bu dosya projenin faz faz yol haritasıdır. Her faz bitmeden bir sonrakine geçilmez. Bir görev bittiğinde kutucuğunu işaretle, faz bittiğinde AGENTS.md'deki tabloyu güncelle.

**Referans:** `reference/opencode` = sst/opencode (TypeScript, MIT). Yalnızca okunur, kod kopyalanmaz, davranış incelenip Rust'ta yeniden tasarlanır.

---

## Faz 0 — Hazırlık

**Amaç:** Temiz, kuralları belli bir repo.

- [x] GitHub reposunu oluştur
- [x] `reference/opencode` olarak sst/opencode'u git submodule ekle
- [x] MIT `LICENSE` ekle, OpenCode telif notunu `NOTICE` dosyasında koru
- [x] `README.md`: proje amacı, **"Bu proje resmi değildir"** uyarısı, EVREN ile ilişkisinin açıklaması
- [x] Cargo workspace ve boş crate'leri oluştur: `evren-client`, `core`, `policy`, `masking`, `mcp-office`
- [x] `AGENTS.md`, `CLAUDE.md`, `docs/PLAN.md` dosyalarını ekle
- [x] GitHub Actions: `fmt`, `clippy`, `test`, `cargo audit` (Windows + Linux)
- [ ] `SECURITY.md`: güvenlik açığı bildirme yolu
  - 2026-12-06 kullanıcı kararıyla açık devredildi; kullanıcı görevi yeniden başlattığında ele alınacak.

**Bitti sayılır:** Boş workspace CI'da yeşil. (Doğrulama: main `57c9269`, CI run `47644313974`, Windows + Linux başarılı.)

---

## Faz 1 — Rust çekirdek (arayüzsüz)

**Amaç:** Terminalden çalışan, güvenli, EVREN'e bağlanan bir ajan.

### 1.1 `policy`
- [ ] `policy.toml` okuyucu (kullanıcı ayarı + yönetici dosyası; yönetici kilidi her zaman kazanır) — okuyucu hazır, programa T2.25 bağlayacak
  - Windows: `C:\ProgramData\evren-ajan\policy.toml`
  - Linux: `/etc/evren-ajan/policy.toml`
- [ ] Mod: `secure` (varsayılan) / `open` — bugün yalnızca `secure` var; `open` Faz 5
- [x] Host allowlist'li tek HTTP istemcisi; listede olmayan istek gönderilmeden reddedilir
- [x] Kurumsal proxy ve özel CA sertifikası desteği
- [x] Onay seviyeleri: okuma (otomatik), yazma/silme/komut (kullanıcı onayı)
- [x] Denetim kaydı (zaman, araç, hedef; içerik yazılmaz)

### 1.2 `evren-client`
- [x] `/v1/models`, `/v1/models/{id}`, `/v1/quota`
- [x] Terms akışı: status → text → kullanıcı onayı → accept
- [x] `/v1/chat/completions` SSE istemcisi (`reasoning` / `reasoning_content`, keep-alive yorumlarını atlama, 120 sn zaman aşımı)
- [x] Araç çağrısı (tool calls) ayrıştırma
- [x] Hata tipleri `error.code` üzerinden; `Retry-After` desteği; `execution_unknown` için tekrar denememe
- [x] `keyring` ile anahtar saklama
- [x] `wiremock` ile testler

### 1.3 `core`
- [x] Ajan döngüsü: mesaj → model → araç çağrısı → onay → çalıştırma → sonuç → model
- [x] Sabit sistem istemi ve araç tanımları (önbellek için)
- [x] Temel araçlar: dosya listele, oku, yaz, düzenle
- [x] Oturum geçmişi (yerel, şifreli)
- [x] Değişiklikleri geri alma (dosya anlık görüntüsü)
- [x] Basit CLI: `evren-ajan login`, `evren-ajan chat`

**Bitti sayılır:** CLI'dan giriş yapılıyor, şartlar onaylanıyor, ajan bir klasördeki dosyayı okuyup düzenleyebiliyor, allowlist dışı istek engelleniyor, testler geçiyor. Kanıtlar: `docs/notes/T1.29.md` (benzetilmiş sunucuyla; gerçek EVREN denemesi kullanıcıda).

---

## Faz 2 — Ofis araçları

**Amaç:** Memur ve öğretmenin günlük dosyalarıyla çalışabilmek.

### 2.1 `masking`
- [x] TC kimlik no (sağlama algoritmasıyla doğrulanmış)
- [x] IBAN (mod-97 doğrulaması), telefon, e-posta
- [x] Maskele → modele gönder → yanıtta geri çöz
- [ ] Yönetici politikasıyla açılıp kapatılabilir

### 2.2 `mcp-office` (yerleşik MCP sunucusu)
- [x] Excel oku/yaz (dosyanın kalanını koruyan kendi düzenleyicimiz)
- [x] Formül, biçim ve sayfa işlemleri
- [x] `.ods` desteği (Pardus / LibreOffice)
- [x] Word oku/yaz: `docx-rs`
- [ ] PDF metin çıkarma; taranmış PDF için EVREN `/v1/ocr`
- [ ] Ajan bu araçları MCP üzerinden kullanıyor

### 2.3 Hafıza (yerel, şifreli)
- [x] Şifreli hafıza deposu: hakkımda, kurallar, son oturum, açık işler, notlar (düz dosya yok)
- [ ] Onaylı hafıza araçları; TC kimlik no, IBAN ve anahtarlar kaydedilmez
- [ ] Oturum başında sınırlı ve maskeli hafıza bağlamı (sistem istemine girmez)
- [ ] Varsayılan kapalı; yönetici politikasıyla kilitlenebilir

**Bitti sayılır:** "Bu Excel'deki öğrencilerin ortalamasını hesapla, yeni sütuna yaz" gibi bir görev uçtan uca çalışıyor, kişisel veriler maskeli gidiyor.

---

## Faz 3 — Masaüstü uygulama

**Amaç:** Terminal bilmeyen biri kullanabilsin.

- [ ] Tauri uygulama iskeleti, çekirdeğe bağlantı
- [ ] Kurulum sihirbazı:
  - [ ] Portalı tarayıcıda aç, e-Devlet ile giriş yapılmasını anlat
  - [ ] Panoda `evren_llm_` anahtarını otomatik algıla
  - [ ] Yanlış anahtar türü uyarısı (`evren_plt_`)
  - [ ] Şartları göster, kullanıcı onayı al
  - [ ] Adım adım görseller, "Takıldım" yardımı
- [ ] "Resmileşmesine destek ol" ekranı → EVREN Forum / Oylama Merkezi / Sorun Panosu
- [ ] Sohbet ekranı, dosya sürükle-bırak
- [ ] Onay pencereleri (ne yapılacağı sade dille)
- [ ] Durum çubuğu: 🔒 Güvenli Mod rozeti, kalan kota, kredi, yoğun saat uyarısı
- [ ] Bağlantı hatası: "EVREN'e erişilemiyor… Sorun sürerse BT birimine veya amirine bildir."
- [ ] Hafıza ekranı (gör, düzelt, sil) ve sihirbazda isteğe bağlı açma adımı
- [ ] Tam Türkçe arayüz

**Bitti sayılır:** Teknik olmayan bir test kullanıcısı yardım almadan kurulumu bitirip bir Excel işini yaptırabiliyor.

---

## Faz 4 — Skill sistemi

**Amaç:** Hazır iş kalıpları ve kullanıcının kendi skill'lerini ekleyebilmesi.

- [x] SKILL.md formatında skill yükleyici (OpenCode / Claude ile uyumlu)
- [ ] Skill ekleme / kaldırma arayüzü
- [ ] Hazır skiller:
  - [x] Resmi yazı (Resmi Yazışma Yönetmeliği'ne uygun)
  - [x] Dilekçe
  - [x] Tutanak
  - [x] Toplantı tutanağı / karar defteri
  - [x] Not çizelgesi ve sınıf listeleri
  - [x] BEP hazırlama
  - [ ] Beni tanı (hafızayı ilk doldurma)
- [ ] Skill'ler ağ erişimi isteyemez (policy kontrolü)

---

## Faz 5 — Açık Mod

**Amaç:** İsteyen kullanıcı başka modelleri de kullanabilsin.

- [ ] Diğer sağlayıcılar `open-providers` Cargo feature'ı arkasında
- [ ] Varsayılan kapalı; yönetici kilidi varsa açılamaz
- [ ] Açık Moda geçişte net uyarı: "Verileriniz yurt dışındaki sunuculara gidebilir."
- [ ] Kamu derlemesi bu feature olmadan yapılır

---

## Faz 6 — Dağıtım

**Amaç:** İmzalı, güvenilir ve kolay kurulum.

- [ ] GitHub Actions ile sürüm derleme
- [ ] Sigstore / cosign imzası, SLSA provenance
- [ ] Windows kod imzası (SignPath Foundation başvurusu)
- [ ] Windows MSI, Pardus / Debian `.deb`
- [ ] İmza doğrulamalı otomatik güncelleme (yalnızca GitHub Releases)
- [ ] SBOM üretimi
- [ ] BT birimleri için kurulum ve `policy.toml` kılavuzu
- [ ] GPO ile toplu dağıtım dokümanı

---

## Faz 7 — Ekran yardımcısı

**Amaç:** Dosyası olmayan kurum programlarında, kullanıcının gözü önünde ve onayıyla yardım etmek.

- [ ] Ekran görüntüsü göndermeden, erişilebilirlik bilgisini maskeli metin olarak okuma (önce Windows)
- [ ] Varsayılan kapalı; yalnızca seçilen uygulama; e-Devlet, banka ve şifre alanları yasak; yönetici kilidi
- [ ] Her tıklama ve yazma onaylı; fare hareketi veya Esc durdurur
- [ ] Açıkken sürekli görünen gösterge
- [ ] Pardus için araştırma

**Bitti sayılır:** Dosyası olmayan örnek bir programda onaylı bir iş uçtan uca yapılıyor; modele hiçbir ekran görüntüsü gitmiyor.

---

## Sürekli işler (her fazda)

- Güvenlik gözden geçirmesi: yeni ağ çağrısı, yeni araç, yeni bağımlılık
- Türkçe araç çağrısı test seti: hangi EVREN modelinin tutarlı çalıştığını ölç (`glm-5.3`, `deepseek-v4.1-flash`, `qwen3.8-flash-next`)
- Dokümantasyon ve kullanıcı kılavuzu
