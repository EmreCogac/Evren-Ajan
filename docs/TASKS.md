# TASKS.md — Görev listesi

Bu dosya, ajanların hangi işi aldığını ve bitirdiğini izlediği listedir. Kurallar `AGENTS.md` → **"Görev akışı"** bölümündedir; görev almadan önce onu oku.

Faz planı `docs/PLAN.md` dosyasındadır; burada tüm fazların (0–6) görevleri vardır. **Yalnızca `AGENTS.md`'de aktif olan fazın görevi alınır.** Her faz, öncekinin kapanış görevi `[x]` olmadan başlamaz (T0.8, T1.29, T2.20, T3.19, T4.12, T5.9). OpenCode incelemesi `docs/REFERENCE_NOTES.md`'dedir; öneriler ve açık sorular dosyanın sonundadır.

## Durum işaretleri

| İşaret | Anlamı | Satır sonuna yazılacak |
|---|---|---|
| `[ ]` | Boşta | — |
| `[~]` | Üzerinde çalışılıyor | `— Ajan: <ajan-adı> · <tarih>` |
| `[x]` | Bitti | `— Ajan: <ajan-adı> · <tarih> · <commit hash>` |
| `[!]` | Onay bekliyor (yalnızca Orta) | `— Ajan: <ajan-adı> · <tarih> · <commit hash>` |

- Ajan adı biçimi: `<araç>/<model>` (örn. `claude-code/opus-5.5`, `opencode/glm-5.3`, `codex/deepseek-v4.1-flash`). Ortamda `AGENT_NAME` değişkeni tanımlıysa o kullanılır.
- Tarih biçimi: `YYYY-MM-DD`.
- Bir bağımlılık yalnızca `[x]` ise tamamlanmış sayılır; `[!]` yetmez.

## Zorluk seviyeleri

- **Kolay:** tek dosya, bağımsız, kısa sürer. (Modülü bağlamak için `lib.rs`'ye `mod` satırı eklemek serbesttir.)
- **Normal:** tek crate veya tek konu, birkaç dosya, test gerektirir.
- **Orta:** birden fazla modülü etkiler veya güvenlik açısından kritiktir. Bitince `[!]` olur ve **insan onayı** gerekir.
- Fazın sonradan eklenen görevlerinde kimlik sırası dosya sırasından farklı olabilir; seçimde dosya sırası geçerlidir.

## Tüm görevler için ortak "bitti" koşulları

Her görevin kendi kriterine ek olarak:

- `cargo fmt`, `cargo clippy -- -D warnings` ve `cargo test` temiz.
- Yeni bağımlılık eklendiyse `cargo audit` çalıştırılmış (kurulu değilse: `cargo install cargo-audit`) ve lisansın MIT/Apache-2.0 uyumlu olduğu doğrulanmış.
- Ağ kodu testleri `wiremock` kullanır; gerçek API'ye istek atılmaz.
- Bir crate'e ilk dokunan görev, şablondan kalan `add` fonksiyonunu ve testini kaldırır.

---

## Faz 0 — Hazırlık

Bu liste oluşturulmadan önce tamamlananlar (görev açılmadı): GitHub reposu, Cargo workspace ve boş crate'ler, `AGENTS.md`, `CLAUDE.md`, `docs/PLAN.md`. `PLAN.md` kutucukları T0.8'de işaretlenir.

### Kolay

- [x] **T0.1** — `.gitignore`'a `target/` ekle ve commit edilmiş `target/` klasörünü git takibinden çıkar — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · f7028ffebda454bf3c32e53ddc997f2cbec16f9a
  - Yer: `.gitignore` (git index: `target/`)
  - Bağımlı: —
  - Bitti sayılır: `git ls-files target` boş; `cargo test` sonrasında `git status` içinde `target/` görünmüyor. Git geçmişi yeniden yazılmamış, `reference/` değiştirilmemiş.

- [x] **T0.2** — MIT `LICENSE` dosyası ekle — Ajan: claude-code/haiku-5.5 · 2026-12-06 · 26f64bb797c817c4f03fb09ff00f43ab3ec7690f
  - Yer: `LICENSE`
  - Bağımlı: T0.1
  - Bitti sayılır: Standart MIT metni mevcut; telif sahibi adı kullanıcıya sorularak yazılmış.

- [x] **T0.3** — `README.md` yaz: amaç, "Bu proje resmi değildir" uyarısı, EVREN ile ilişki — Ajan: claude-code/haiku-5.5 · 2026-12-06 · 95bf02f4c58c4cf5853d9a04b0c8e0865a33a95e
  - Yer: `README.md`
  - Bağımlı: T0.1
  - Bitti sayılır: Türkçe ve sade metin; uyarı dosyanın en üstünde görünür; resmiyet izlenimi veren ifade veya logo yok.

- [~] **T0.4** — `SECURITY.md` yaz: güvenlik açığı bildirme yolu — Ajan: claude-code/haiku-5.5 · 2026-12-06
  - Yer: `SECURITY.md`
  - Bağımlı: T0.1
  - Bitti sayılır: Bildirim kanalı kullanıcıya onaylatılmış (öneri: GitHub private vulnerability reporting); kişisel e-posta izinsiz yazılmamış; açığın herkese açık issue ile bildirilmemesi isteniyor.

- [x] **T0.5** — `NOTICE` dosyasında OpenCode telif notunu koru — Ajan: claude-code/haiku-5.5 · 2026-12-06 · c6e900626808066c4954c92f42fe7b220df1440c
  - Yer: `NOTICE`
  - Bağımlı: T0.6
  - Bitti sayılır: Telif satırı ve MIT izin metni `reference/opencode/LICENSE` dosyasından aynen alınmış; projenin OpenCode'u yalnızca referans aldığı belirtilmiş.

- [x] **T0.11** — `README.md` lisans satırını mevcut kök `LICENSE` dosyasına bağla ("hazırlık aşamasındadır" ifadesini kaldır) — Ajan: claude-code/haiku-5.5 · 2026-12-06 · 898d8194881a15fa0349f12cde9b7ef11b274a33
  - Yer: `README.md`
  - Bağımlı: T0.2, T0.3
  - Bitti sayılır: "Lisans dosyası hazırlık aşamasındadır" cümlesi kalkmış; README kök `LICENSE` (MIT) dosyasına doğru bağlanıyor; etkin lisansın depodaki dosya olduğu yazıyor, uygulamanın yayımlandığı iddia edilmiyor; diğer README içeriği aynen korunmuş.

### Normal

- [x] **T0.6** — OpenCode'u `reference/opencode` altına git submodule olarak ekle — Ajan: emre (manuel) · 2026-12-03 · opencode@20828e9
  - Yer: `.gitmodules`, `.gitignore`, `reference/opencode`, `.git/modules/reference/opencode`
  - Bağımlı: T0.1
  - Not: Kullanıcı kararıyla elle kapatıldı. Klasör dolu (`anomalyco/opencode`), ancak submodule kaydı (`.gitmodules`) henüz yok; aşağıdaki ölçütün bu kısmı T0.10'da izleniyor.
  - Bitti sayılır: `git submodule status` tek bir commit'e sabitlenmiş submodule gösteriyor; temiz bir klonda `git submodule update --init` çalışıyor; submodule içeriği değiştirilmemiş; `.gitignore`'daki `/reference/opencode/` satırı kaldırılmış.

- [x] **T0.7** — GitHub Actions CI: `fmt`, `clippy`, `test`, `cargo audit` (Windows + Linux) — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · 49e50038d26544b19efba74c18df588ee1c24830
  - Yer: `.github/workflows/ci.yml`
  - Bağımlı: T0.1
  - Bitti sayılır: Boş workspace iki işletim sisteminde de CI'da yeşil; `main` ve `task/**` dallarında çalışıyor; iş akışı izinleri salt okunur; submodule indirilmiyor; gizli anahtar kullanılmıyor.

- [x] **T0.9** — `reference/opencode` inceleme notları ve tüm fazların görev gözden geçirmesi — Ajan: claude-code/sonnet-5.5 · 2026-12-03 · ac0af86
  - Yer: `docs/REFERENCE_NOTES.md`, `docs/TASKS.md`, `docs/notes/T0.9.md`, `AGENTS.md`
  - Bağımlı: T0.6
  - Bitti sayılır: Ajan döngüsü, araç sistemi, izinler, MCP, skill yükleyici, oturum saklama, sağlayıcı katmanı ve arayüz dosya yollarıyla anlatılmış; her biri crate ve fazla eşlenmiş; Güvenli Modda taşınmayacaklar listelenmiş; Faz 0–6 görevleri ve öneriler `TASKS.md`'de; `reference/` değiştirilmemiş.

- [x] **T0.10** — `reference/opencode` klasörünü git submodule olarak kaydet — Ajan: claude-code/sonnet-5.5 · 2026-12-06 · f4ee0645bfa3feb866f6227f419a7575c983f765
  - Yer: `.gitmodules`, `.gitignore`, git index
  - Bağımlı: T0.1, T0.6
  - Not: Ö1 yanıtlandı (submodule). Kullanıcı isteğiyle T0.1'den önce yapıldı.
  - Bitti sayılır: `git submodule status` `20828e9` (veya kullanıcının seçtiği) commit'i gösteriyor; temiz klonda `git submodule update --init` çalışıyor; `.gitignore`'daki `/reference/opencode/` satırı kaldırılmış; `reference/` içindeki dosyalar değişmemiş.

### Orta

- [x] **T0.8** — Faz 0 kapanışı: doğrula, `PLAN.md` ve `AGENTS.md` faz tablosunu güncelle, Faz 1'i aktif yap — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · cd3ac2c9e488dcb1e1b78b9c890fa455871cbcb7
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T0.1, T0.2, T0.3, T0.5, T0.6, T0.7, T0.9, T0.10
  - Not: T0.4 (`SECURITY.md`) önkoşulu 2026-12-06 kullanıcı kararıyla açık devredildi; `SECURITY.md` kutusu açıkken kalan Faz 0 ölçütleri doğrulanacak.
  - Bitti sayılır: `main` üzerinde CI yeşil; Faz 0 kutucukları işaretli; faz tablosunda Faz 0 bitti, Faz 1 "⏳ Aktif"; insan onayı verilmiş.

---

## Faz 1 — Rust çekirdek (arayüzsüz)

### Kolay

- [x] **T1.1** — İçerikteki `<think>` / `</think>` etiketlerini kaçışlayan fonksiyon — Ajan: codex/gpt-6-luna · 2026-12-06 · 40a94b19ab1a33e54bb19aa4c3b078918791d9c3
  - Yer: `crates/evren-client/src/escape.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Açılış ve kapanış etiketleri `AGENTS.md` §6'ya uygun kaçışlanıyor; etiketsiz metin değişmiyor; birim testleri var.

- [x] **T1.2** — `x-evren-daily-remaining-tokens` başlığından kalan kotayı okuma — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · 3d1b4d0637146e3058c446bcb2a60fd36a88cbe8
  - Yer: `crates/evren-client/src/quota.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Geçerli, eksik ve bozuk başlık değerleri testli; hiçbirinde panik yok.

- [x] **T1.3** — Model veri tipleri ve `capabilities.tools == true` filtresi — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · f11e4fa44c4922202760f148f7fd435b3ffef045
  - Yer: `crates/evren-client/src/models.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Örnek JSON ayrıştırılıyor; bilinmeyen alanlar hata vermiyor; `capabilities` eksikse model araç desteksiz sayılıyor; testli.

- [x] **T1.4** — Hata türleri için sade, suçlamayan Türkçe kullanıcı mesajları — Ajan: codex/gpt-5.6-luna · 2026-12-06 · 88dabd6631044f202d1a0a5a540618b09a3a8d12
  - Yer: `crates/evren-client/src/messages.rs`
  - Bağımlı: T1.6
  - Bitti sayılır: Her hata türünün mesajı var; bağlantı hatası metni `AGENTS.md` §6 ile birebir aynı; `402` Kredi Merkezi'ne yönlendiriyor; mesajlarda anahtar veya ham yanıt yok; testli.

- [x] **T1.5** — Sabit sistem istemi — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · 5432a79d2793f391c3373b115bb698d2f1ebc461
  - Yer: `crates/core/src/prompt.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: İstem her çağrıda bayt bayt aynı (tarih, kullanıcı adı gibi değişken içermiyor); projeyi resmi gibi tanıtmıyor; testli.

- [x] **T1.31** — Uzun araç çıktısını sınırlama (satır ve bayt üst sınırı) — Ajan: codex/gpt-5.6-luna · 2026-12-06 · dbda081e9c1d0a54f01f0f7a4c44192c1f78f4cf
  - Yer: `crates/core/src/output.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Sınır aşılınca çıktı kırpılıyor ve kırpıldığı belirtiliyor; UTF-8 karakteri bölünmüyor; tam çıktı diske yazılmıyor; testli.

- [x] **T1.35** — `serde_json` güvenlik uyarılarını gider (RUSTSEC-2026-0649, -0650, -0659) — Ajan: claude-code/sonnet-5.6 · 2026-12-24 · 1c816d4905dda6f1dd88e5350a156878d9be78c4
  - Yer: `Cargo.lock`
  - Bağımlı: T0.8
  - Bitti sayılır: `serde_json` 1.0.157 veya üstü; `cargo audit` açık bildirmiyor; `main` CI yeşil.

### Normal

- [x] **T1.6** — Hata tipleri: karar `error.code` üzerinden, `Retry-After` ayrıştırma — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · 684f4307136b9df08bf68e86fedc617526fd707e
  - Yer: `crates/evren-client/src/error.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: `AGENTS.md` §6'daki tüm kodlar ve bilinmeyen kod durumu testli; mesaj metnine göre karar veren kod yok; `thiserror` kullanılıyor.

- [x] **T1.7** — API anahtarı tipi: önek doğrulama ve gizlenmiş `Debug` — Ajan: codex/gpt-5.6-luna · 2026-12-06 · 062637fae48f6f2e174a861994977b64688091ff
  - Yer: `crates/evren-client/src/auth.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: `evren_llm_` kabul, `evren_plt_` ve diğerleri anlaşılır hatayla ret; `Debug` çıktısı ve hata mesajları anahtarı içermiyor; testli.

- [x] **T1.8** — İstemci temeli ve `/v1/models`, `/v1/models/{id}`, `/v1/quota` — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · 6f7021773692b98cee8abc6755752995d2136148
  - Yer: `crates/evren-client/src/`
  - Bağımlı: T1.2, T1.3, T1.6, T1.7, T1.15
  - Bitti sayılır: Tüm istekler `policy` istemcisinden geçiyor; yalnızca tek kimlik başlığı gönderiliyor; üç uç nokta `wiremock` ile testli.

- [x] **T1.9** — Akıştaki araç çağrısı (tool call) parçalarını birleştirme — Ajan: claude-code/sonnet-5.5 · 2026-12-07 · 093f7ff9e0c8dd1a4b45a641c6ad9bb2526c49f3
  - Yer: `crates/evren-client/src/tool_calls.rs`
  - Bağımlı: T1.20
  - Bitti sayılır: Parçalı argümanlar, birden fazla çağrı ve bozuk JSON testli; eksik çağrı çalıştırılabilir olarak dönmüyor.

- [x] **T1.10** — Mesaj tipleri, `Tool` arayüzü ve araç kayıt defteri — Ajan: claude-code/sonnet-5.5 · 2026-12-06 · 8f2a5c5365d280a177bca9fe9cf95c5cbf5c6913
  - Yer: `crates/core/src/`
  - Bağımlı: T1.17
  - Bitti sayılır: Her araç onay seviyesi belirtmeden kaydedilemiyor; araç tanımları her seferinde aynı sırada ve aynı baytlarla serileştiriliyor; testli.

- [x] **T1.11** — Okuma araçları: dosya listele, dosya oku — Ajan: claude-code/sonnet-5.6 · 2026-12-24 · fa74fe337b2844081199eeb8a4393436610e4ccc
  - Yer: `crates/core/src/tools/`
  - Bağımlı: T1.10, T1.18, T1.23, T1.31, T1.33
  - Bitti sayılır: Onay seviyesi "okuma"; klasör dışına erişim reddediliyor; büyük ve ikili dosyalar anlaşılır Türkçe hatayla ele alınıyor; her işlem denetim kaydına yazılıyor; testli.

- [x] **T1.12** — Dosya anlık görüntüsü ve değişiklikleri geri alma — Ajan: claude-code/sonnet-5.6 · 2026-12-24 · baa07d86838e2b6182ac581447f5a7d30ab47fac
  - Yer: `crates/core/src/snapshot.rs`
  - Bağımlı: T1.23
  - Bitti sayılır: Değiştirme ve yeni dosya oluşturma geri alınabiliyor; anlık görüntü alınamazsa yazma engelleniyor; testli.

- [x] **T1.13** — CLI iskeleti: `evren-ajan` ikilisi, `login` ve `chat` alt komutları (boş) — Ajan: opencode/deepseek-v4.1-flash · 2026-12-06 · 4ee140783ca99ae970b245228e3a3884af4d933c
  - Yer: `crates/cli/` (yeni crate; `AGENTS.md` §3 klasör yapısına eklenir)
  - Bağımlı: T0.8
  - Bitti sayılır: `--help` Türkçe; `anyhow` ve `tracing` kurulu; log çıktısı yalnızca yerelde; alt komutlar "henüz hazır değil" diyor; testli.

- [x] **T1.33** — Metin kodlaması ve satır sonlarını koruma (UTF-8, BOM, CRLF, Windows-1254) — Ajan: codex/gpt-6.2-sol · 2026-12-06 · dcf901114eb694019a7fd257b68630a42b124dc8
  - Yer: `crates/core/src/text.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Okunup yazılan dosyanın kodlaması ve satır sonu değişmiyor; Türkçe karakterler testli; tanınmayan kodlamada dosya bozulmadan Türkçe hata veriliyor.

- [x] **T1.34** — Türkçe araç çağrısı test seti ve ölçüm aracı — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 762055b
  - Yer: `crates/cli/src/eval/`, `docs/`
  - Bağımlı: T1.9, T1.20, T1.22
  - Bitti sayılır: Senaryolar sahte veri içeriyor; otomatik testler `wiremock` kullanıyor; gerçek ölçümü yalnızca kullanıcı kendi anahtarıyla elle başlatıyor; model bazında sonuç raporu üretiliyor.

### Orta

- [x] **T1.14** — `policy.toml` okuyucu: `secure` (varsayılan) / `open` modu, yönetici kilidi — Ajan: codex/gpt-6.2-sol · 2026-12-06 · afe3786681ae905b93b3ba13028b105cd934cc74
  - Yer: `crates/policy/src/config.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Windows ve Linux yönetici yolları `cfg` ile ayrılmış; yönetici kilidi her zaman kazanıyor; dosya yoksa mod `secure`; bozuk yönetici dosyası güvenli tarafta kalıyor; testli.

- [x] **T1.15** — Host allowlist'li tek HTTP istemcisi — Ajan: codex/gpt-6.2-sol · 2026-12-06 · 28cea056083f99108eec2b793ab183985711c5ed
  - Yer: `crates/policy/src/http.rs`
  - Bağımlı: T1.14
  - Bitti sayılır: Liste dışı istek ağa çıkmadan reddediliyor; yönlendirmeler de denetleniyor; güvenli modda yalnızca EVREN'e HTTPS; `reqwest` rustls; alt alan adı ve URL hileleri testli.

- [x] **T1.16** — Kurumsal proxy ve özel CA sertifikası desteği — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 316b7c8824138bcc92cd7df95372e687a7aac8f7
  - Yer: `crates/policy/src/http.rs`, `crates/policy/src/config.rs`
  - Bağımlı: T1.15
  - Bitti sayılır: Proxy ve CA ayardan okunuyor; sertifika doğrulamasını kapatan seçenek yok; proxy parolası loglanmıyor; allowlist proxy ile de geçerli; testli.

- [x] **T1.17** — Onay seviyeleri ve onaylayıcı arayüzü — Ajan: codex/gpt-6.2-sol · 2026-12-06 · 440ead623adf2d9725d305fdd03d93811cdd4987
  - Yer: `crates/policy/src/approval.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Okuma otomatik; yazma, silme ve komut kullanıcı onayı istiyor; yanıt yoksa veya hata olursa sonuç "ret"; testli.

- [x] **T1.18** — Denetim kaydı (zaman, araç, hedef; içerik yok) — Ajan: claude-code/sonnet-5.5 · 2026-12-06 · 29953a7583d328932e7f316667c6071705a8b761
  - Yer: `crates/policy/src/audit.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Kayıt yalnızca yerel ve ekleme biçiminde; kayıt tipinde içerik alanı yok; hedefteki satır sonu karakterleri sahte kayıt üretemiyor; testli.

- [x] **T1.19** — Kullanım şartları akışı: status → text → kullanıcı onayı → accept — Ajan: claude-code/sonnet-5.5 · 2026-12-06 · b909b221f2685e4322b51b4199edabb3545b8fc8
  - Yer: `crates/evren-client/src/terms.rs`
  - Bağımlı: T1.8
  - Bitti sayılır: Açık kullanıcı onayı olmadan `accept` çağrılamıyor; onaylanan sürüm numarası gönderiliyor; ret ve sürüm değişikliği `wiremock` ile testli.

- [x] **T1.20** — `/v1/chat/completions` SSE istemcisi — Ajan: claude-code/sonnet-5.5 · 2026-12-06 · e3e7d0b0ad53e671c8ed213344fbb0ddea751a5d
  - Yer: `crates/evren-client/src/chat.rs`, `crates/evren-client/src/sse.rs`
  - Bağımlı: T1.1, T1.8
  - Bitti sayılır: `reasoning` ve `reasoning_content` okunuyor; `:` satırları atlanıyor; okuma zaman aşımı en az 120 sn; düşünen modellerde `max_tokens` en az 2048; bölünmüş parçalar, kopan akış ve `<think>` kaçışı testli.

- [x] **T1.21** — Tekrar deneme kuralları ve `GET /v1/requests/{id}` durum sorgusu — Ajan: claude-code/sonnet-5.5 · 2026-12-07 · 0e1a6e3ef004f7d7791ce14cfd2e2031d57d86bf
  - Yer: `crates/evren-client/src/retry.rs`
  - Bağımlı: T1.8, T1.20
  - Bitti sayılır: `429` `Retry-After` kadar bekliyor; `model_capacity_exhausted` / `service_busy` sınırlı sayıda deneniyor; `execution_unknown` asla otomatik tekrar edilmiyor; testli.

- [x] **T1.22** — `keyring` ile API anahtarı saklama — Ajan: claude-code/sonnet-5.5 · 2026-12-07 · f8eeadf0f7350e9ac2f9d60786a0d04fcfb46290
  - Yer: `crates/evren-client/src/keystore.rs`
  - Bağımlı: T1.7
  - Bitti sayılır: Kaydet, oku, sil çalışıyor; anahtar zinciri yoksa düz dosyaya düşülmüyor, Türkçe hata veriliyor; testler gerçek anahtar zincirine yazmıyor.

- [x] **T1.23** — Çalışma klasörü sınırı (güvenli yol çözümleme) — Ajan: claude-code/sonnet-5.6 · 2026-12-24 · 9eb0dafae8f76c1815c583ff7e84288c0b5fb641
  - Yer: `crates/core/src/paths.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: `..`, mutlak yol, sembolik bağlantı / junction ve Windows özel yolları (UNC, aygıt adları) ile klasör dışına çıkılamıyor; Windows ve Linux için testli.

- [x] **T1.24** — Yazma araçları: dosya yaz, dosya düzenle — Ajan: claude-code/sonnet-5.6 · 2026-12-24 · 433d4df297208ff8c12ffe562c9b9f133e117caf
  - Yer: `crates/core/src/tools/`
  - Bağımlı: T1.11, T1.12, T1.17, T1.18
  - Bitti sayılır: Onaysız yazma mümkün değil; yazmadan önce anlık görüntü alınıyor; klasör dışı reddediliyor; denetim kaydında içerik yok; testli.

- [x] **T1.25** — Ajan döngüsü: mesaj → model → araç çağrısı → onay → çalıştırma → sonuç → model — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 18daddf16be0ad9f4661afd5c60571c2b5063991
  - Yer: `crates/core/src/agent.rs`
  - Bağımlı: T1.5, T1.9, T1.10, T1.17, T1.18, T1.21
  - Bitti sayılır: Sahte model ile uçtan uca test; reddedilen araç çalışmıyor ve modele bildiriliyor; tur sınırı var; sistem istemi ve araç tanımları turlar arasında aynı.

- [x] **T1.26** — Oturum geçmişi: yerel ve şifreli — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 5976ebc91ee227d941a7f5b399e610903613e785
  - Yer: `crates/core/src/history.rs`
  - Bağımlı: T1.10, T1.22
  - Bitti sayılır: Diskte düz metin yok (testle doğrulanmış); şifre anahtarı anahtar zincirinde; kurcalanmış dosya reddediliyor; kullanılan şifreleme kütüphanesi gerekçesiyle belirtilmiş.

- [x] **T1.27** — CLI `login`: anahtar girişi, şartların gösterilmesi ve onayı — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 4803714a51e031959e71e7a867df43c25604aed7
  - Yer: `crates/cli/src/`
  - Bağımlı: T1.4, T1.13, T1.19, T1.22
  - Bitti sayılır: Anahtar ekranda görünmüyor; yanlış anahtar türünde Türkçe uyarı; şartlar yalnızca kullanıcı açıkça onaylarsa kabul ediliyor; `wiremock` ile testli.

- [x] **T1.36** — Şifreli geçmiş deposu: inceleme bulgularının düzeltilmesi — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 6df7246c7add529cb6a8509eb68b44dfd14d5943
  - Yer: `crates/core/src/history.rs`, `crates/evren-client/src/keystore.rs`
  - Bağımlı: T1.26
  - Bitti sayılır: İki klasöre aynı anda ilk kayıtta ikisi de açılabiliyor (her deponun kendi anahtarı var); anahtar bozuk veya kayıpsa mesaj geçmiş anahtarından söz ediyor ve depo sıfırlanabiliyor; silme, oturumun yarım kalmış geçici dosyasını da kaldırıyor; eski dosyanın geri konabilmesi sınırı belgelenmiş; testli.

- [x] **T1.28** — CLI `chat`: akışlı sohbet, onay soruları, geri alma — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 28f567aa2a262316cb51de431a900d4ec4cfe66c
  - Yer: `crates/cli/src/`
  - Bağımlı: T1.24, T1.25, T1.26, T1.27, T1.32, T1.36
  - Bitti sayılır: Seçilen klasörde dosya okunup onayla düzenlenebiliyor ve geri alınabiliyor; yalnızca araç destekli modeller kullanılıyor; kalan kota gösteriliyor; `wiremock` ile testli.

- [x] **T1.30** — Bağlam sınırı yönetimi: uzun sohbette eski araç çıktılarını kısaltma / özetleme — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 6a371f98fc76dc2e88d28006d815ea709db70743
  - Yer: `crates/core/src/context.rs`
  - Bağımlı: T1.25
  - Bitti sayılır: Model sınırı aşılmadan önce devreye giriyor; sistem istemi ve araç tanımları değişmiyor; sığmıyorsa Türkçe hata; sahte model ile testli.

- [x] **T1.32** — Durdurma (iptal) ve yarım kalan araç çağrılarını güvenli kapatma — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 93153c65039c88ec6cc648cd2ba781c4967c3f6a
  - Yer: `crates/core/src/`
  - Bağımlı: T1.25, T1.26
  - Bitti sayılır: Kullanıcı durdurunca akış ve araçlar kesiliyor; yeniden açılışta yarım çağrılar "kesildi" işaretleniyor ve asla otomatik tekrar çalıştırılmıyor; testli.

- [x] **T1.37** — Dosya değiştirmede izinlerin, akışların ve gerçek adın korunması — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 77e4dd9
  - Yer: `crates/core/src/paths.rs`, `crates/core/src/paths/`
  - Bağımlı: T1.23, T1.24
  - Bitti sayılır: Windows'ta özel erişim izinleri ve `Zone.Identifier` akışı, Linux'ta izin, grup ve ek öznitelikler düzenlemede ve geri almada korunuyor; korunamıyorsa dosya değiştirilmeden Türkçe uyarı veriliyor. Geçici dosya hiçbir an özgün dosyadan daha açık değil. Kısa ad (8.3) veya farklı büyük/küçük harfle verilen ad dosyayı yeniden adlandırmıyor; testli.

- [x] **T1.38** — Onay önizlemesi ve denetim kaydındaki eksikler (Faz 1 güvenlik incelemesi) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · ec47da1
  - Yer: `crates/cli/src/chat.rs`, `crates/cli/src/console.rs`, `crates/core/src/registry.rs`, `crates/core/src/tools/write.rs`
  - Bağımlı: T1.28
  - Bitti sayılır: Yazılacak metnin tamamı gösterilmeden onay alınmıyor; gizli karakterler görünür; üzerine yazma ile yeni dosya ayırt ediliyor. Reddedilen işlemler, geri alınan dosya, kayıt silme ve şart onayı içeriksiz denetim kaydında. Sohbette şartlar değişirse kullanıcı yönlendiriliyor; Ctrl+C yalnızca yanıtı durduruyor; testli.

- [x] **T1.29** — Faz 1 kapanışı: uçtan uca doğrulama ve belge güncellemesi — Ajan: claude-code/opus-5.6 · 2026-12-25 · 1d0fd9c
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T1.1, T1.2, T1.3, T1.4, T1.5, T1.6, T1.7, T1.8, T1.9, T1.10, T1.11, T1.12, T1.13, T1.14, T1.15, T1.16, T1.17, T1.18, T1.19, T1.20, T1.21, T1.22, T1.23, T1.24, T1.25, T1.26, T1.27, T1.28, T1.30, T1.31, T1.32, T1.33, T1.34, T1.35, T1.36, T1.37, T1.38
  - Bitti sayılır: `PLAN.md`'deki Faz 1 "bitti sayılır" maddeleri tek tek gösterilmiş (gerçek EVREN denemesini kullanıcı kendi anahtarıyla yapar); CI yeşil; faz güvenlik gözden geçirmesi yapılmış; faz tablosu güncel; Faz 2 görevleri gözden geçirilmiş; insan onayı verilmiş.

---

## Faz 2 — Ofis araçları

### Kolay

- [x] **T2.1** — TC kimlik no bulucu (sağlama algoritmasıyla) — Ajan: claude-code/haiku-5.5 · 2026-12-25 · 6435490
  - Yer: `crates/masking/src/tckn.rs`
  - Bağımlı: T1.29
  - Bitti sayılır: Geçerli numaralar bulunuyor, sağlaması tutmayanlar atlanıyor; yalnızca üretilmiş sahte veriyle testli.

- [x] **T2.2** — IBAN bulucu (mod-97) — Ajan: claude-code/haiku-5.5 · 2026-12-25 · d381b15
  - Yer: `crates/masking/src/iban.rs`
  - Bağımlı: T1.29
  - Bitti sayılır: Boşluklu ve bitişik yazım testli; mod-97 tutmayan dizi eşleşmiyor.

- [x] **T2.3** — Telefon numarası bulucu — Ajan: claude-code/haiku-5.5 · 2026-12-25 · 4f4ff05
  - Yer: `crates/masking/src/phone.rs`
  - Bağımlı: T1.29
  - Bitti sayılır: Yaygın Türkiye yazımları testli; TC kimlik no ve tutarlar telefon sanılmıyor.

- [x] **T2.4** — E-posta bulucu — Ajan: claude-code/haiku-5.5 · 2026-12-25 · cf12707
  - Yer: `crates/masking/src/email.rs`
  - Bağımlı: T1.29
  - Bitti sayılır: Türkçe metin içinde noktalama ile biten adresler testli.

### Normal

- [x] **T2.5** — Sahte verili örnek ofis dosyaları (xlsx, ods, docx, pdf) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 5e776b7
  - Yer: `crates/mcp-office/tests/fixtures/`
  - Bağımlı: T1.29
  - Bitti sayılır: Dosyalarda gerçek kişisel veri yok; Türkçe karakter, formül ve çok sayfa örnekleri var; bir test hepsini buluyor.

- [x] **T2.6** — Excel okuma (`calamine`) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 577d03c
  - Yer: `crates/mcp-office/src/excel/read.rs`
  - Bağımlı: T2.5, T2.18
  - Bitti sayılır: Sayfa listesi ve hücre aralığı okunuyor; büyük dosya sınırlı çıktı veriyor; testli.

- [x] **T2.7** — Excel yazma: hücre ve yeni sütun (`umya-spreadsheet`) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 577d03c
  - Yer: `crates/mcp-office/src/excel/write.rs`
  - Bağımlı: T2.6
  - Bitti sayılır: Onay seviyesi "yazma"; yazmadan önce anlık görüntü; dokunulmayan hücre, biçim ve sayfalar korunuyor; testli.

- [x] **T2.8** — Excel formül, biçim ve sayfa işlemleri — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 577d03c
  - Yer: `crates/mcp-office/src/excel/`
  - Bağımlı: T2.7
  - Bitti sayılır: Formül yazma, temel biçim, sayfa ekleme / adlandırma / silme onaylı çalışıyor; testli.

- [x] **T2.9** — `.ods` okuma ve yazma — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · c816821
  - Yer: `crates/mcp-office/src/ods.rs`
  - Bağımlı: T2.5, T2.18
  - Bitti sayılır: LibreOffice örneği okunup yazılıyor; kaybolabilecek özellik varsa kullanıcı uyarılıyor; testli.

- [x] **T2.10** — Word okuma (`docx-rs`) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · c6fb3b2
  - Yer: `crates/mcp-office/src/word/read.rs`
  - Bağımlı: T2.5, T2.18
  - Bitti sayılır: Paragraf, başlık ve tablo metni okunuyor; testli.

- [x] **T2.11** — Word oluşturma ve düzenleme — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · c6fb3b2
  - Yer: `crates/mcp-office/src/word/write.rs`
  - Bağımlı: T2.10
  - Bitti sayılır: Onay ve anlık görüntü var; Türkçe karakter ve tablo testli; korunamayan içerik varsa özgün dosyanın üzerine yazılmıyor.

- [x] **T2.12** — PDF metin çıkarma — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 14dd977
  - Yer: `crates/mcp-office/src/pdf.rs`
  - Bağımlı: T2.5, T2.18
  - Bitti sayılır: Metinli PDF okunuyor; taranmış PDF ayırt ediliyor; hiçbir ağ çağrısı yok; testli.

- [x] **T2.23** — Oturum başında sınırlı hafıza bağlamı — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · ab2a87c
  - Yer: `crates/core/src/memory/context.rs`
  - Bağımlı: T2.15, T2.21, T2.24
  - Bitti sayılır: Sistem istemine girmiyor; ayrı mesaj olarak oturum başında bir kez ekleniyor ve oturum boyunca değişmiyor. İçerik veri olarak işaretli (talimat, onay ve güvenlik kurallarını değiştiremiyor). Boyut sınırı var, kırpılan yer belirtiliyor. Modele maskelenerek gidiyor; hafıza kapalıysa hiçbir şey eklenmiyor; testli.

### Orta

- [x] **T2.13** — Maskeleme motoru: maskele ve yanıtta geri çöz — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · c4099ab
  - Yer: `crates/masking/src/engine.rs`
  - Bağımlı: T2.1, T2.2, T2.3, T2.4
  - Bitti sayılır: Aynı değer aynı yer tutucuyu alıyor; akışta bölünmüş yer tutucu çözülüyor; eşleme tablosu loglanmıyor ve düz metin saklanmıyor; testli.

- [x] **T2.14** — Maskelemenin yönetici politikasıyla açılıp kapatılması — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · e4bdd00
  - Yer: `crates/policy/src/config.rs`, `crates/masking`
  - Bağımlı: T2.13
  - Bitti sayılır: Varsayılan açık; yönetici kilidi kazanıyor; bozuk ayarda açık kalıyor; testli.

- [x] **T2.15** — Modele giden tüm metinleri maskeleme katmanından geçirme — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 9b01f74
  - Yer: `crates/core`, `crates/masking`
  - Bağımlı: T2.13, T2.14
  - Bitti sayılır: Kullanıcı mesajı, araç sonucu ve geçmiş maskeli gidiyor; araç argümanları dosyaya yazılmadan çözülüyor; giden istek gövdesi `wiremock` ile denetleniyor.

- [x] **T2.16** — `mcp-office` yerleşik MCP sunucusu ve onay seviyeleri — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 8233755
  - Yer: `crates/mcp-office/src/server.rs`
  - Bağımlı: T2.8, T2.9, T2.11, T2.12
  - Bitti sayılır: Her aracın onay seviyesi var; ağ portu açılmıyor; araç tanımları sabit sırada; testli.

- [x] **T2.17** — Çekirdeğin MCP istemcisi: yalnızca yerleşik sunucu — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 516ffaa
  - Yer: `crates/core/src/mcp.rs`
  - Bağımlı: T2.15, T2.16
  - Bitti sayılır: Dış MCP sunucusu eklenemiyor; onay ve denetim kaydı uygulanıyor; sunucu hatası ajanı çökertmiyor; testli.

- [x] **T2.18** — Güvenilmeyen dosyalara karşı sınırlar — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 93745c1
  - Yer: `crates/mcp-office/src/limits.rs`
  - Bağımlı: T1.29
  - Bitti sayılır: Boyut ve açılmış boyut sınırı (zip bombası), XML dış varlıkları kapalı, makrolar asla çalıştırılmıyor; kötü örneklerle testli.

- [x] **T2.19** — Taranmış PDF için EVREN `/v1/ocr` — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · ea1f24c
  - Yer: `crates/evren-client/src/ocr.rs`, `crates/mcp-office/src/pdf.rs`
  - Bağımlı: T2.12, T2.15
  - Bitti sayılır: Görüntü maskelenemediği için her gönderimde açık uyarı ve onay; yalnızca base64 data URI; `policy` istemcisi; `wiremock` ile testli.

- [x] **T2.21** — Şifreli hafıza deposu — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 73e7d36
  - Yer: `crates/core/src/memory/`
  - Bağımlı: T1.26, T1.29
  - Bitti sayılır: Hafıza çalışma klasörünün dışında, uygulama veri klasöründe; bölümler: hakkımda, kurallar, son oturum, açık işler, serbest notlar. Şifreleme T1.26 ile aynı yöntem, anahtar anahtar zincirinde ve geçmiş anahtarından ayrı (T1.36); eski dosya geri konursa silinen kayıt geri gelebileceği belgelenmiş; diskte düz metin yok (testle doğrulanmış); anahtar zinciri yoksa düz dosyaya düşülmüyor. Kurcalanmış kayıt reddediliyor; boyut sınırı var; tümü silinebiliyor; testli.

- [x] **T2.24** — Hafızayı açma/kapama ve yönetici kilidi — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · e4bdd00
  - Yer: `crates/policy/src/config.rs`
  - Bağımlı: T2.21
  - Bitti sayılır: Varsayılan kapalı; yalnızca kullanıcı açıkça açarsa etkin; `policy.toml` yönetici kilidi her zaman kazanıyor; bozuk ayarda kapalı kalıyor; testli.

- [x] **T2.22** — Hafıza araçları: oku, ara, kaydet, değiştir, sil — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · ab2a87c
  - Yer: `crates/core/src/tools/`, `crates/core/src/memory/`
  - Bağımlı: T2.13, T2.21, T2.24
  - Bitti sayılır: Okuma ve arama otomatik; kaydetme, değiştirme, silme onaylı ve yazılacak metin onayda tam gösteriliyor. TC kimlik no, IBAN ve API anahtarı (`evren_llm_` / `evren_plt_` öneki dahil) içeren kayıt reddediliyor. Araçlar yalnızca hafıza deposuna erişiyor. Arama Türkçe büyük/küçük harfi (İ/ı) doğru eşliyor. Denetim kaydında içerik yok; testli.

- [x] **T2.26** — Resmi yazı için Word aracının eksikleri — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · c86d766
  - Yer: `crates/mcp-office/src/word/`
  - Bağımlı: T2.11
  - Not: T4.1–T4.4 yazılırken bulundu.
  - Bitti sayılır: Kenar boşluğu seçilebiliyor (yönetmelik 1,5 cm); paragraf arası boşluk kapatılabiliyor; sayfa numarası ve kenarlıksız imza tablosu var; var olan tabloya satır, belgeye tablo eklenebiliyor. LibreOffice'in iki parçada sakladığı aynı üst bilgi birlikte değişiyor. Belgenin kalanı korunuyor; testli.

- [x] **T2.27** — Kullanıcının kendi gizleme listesi (ad, okul adı gibi) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 90a3a73
  - Yer: `crates/masking/`, `crates/core/src/masked.rs`
  - Bağımlı: T2.15
  - Not: Ö9 için önlem; maskeleme ad, adres ve sağlık bilgisini kendiliğinden tanımıyor.
  - Bitti sayılır: Kullanıcı gizlenecek sözcükleri yazabiliyor; Türkçe ekler ve büyük/küçük harfle de bulunuyor; liste yalnızca oturumda ya da şifreli duruyor, loga ve modele gitmiyor; testli.

- [x] **T2.25** — Politika, maskeleme, hafıza ve ofis araçlarının CLI'ya bağlanması — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · b99ad08
  - Yer: `crates/cli/src/`
  - Bağımlı: T2.15, T2.16, T2.17, T2.19, T2.22, T2.23, T2.24
  - Bitti sayılır: `PolicyConfig` ve kullanıcı ayarları başlangıçta bir kez okunuyor; maskeleme varsayılan açık, hafıza varsayılan kapalı ve durumları kullanıcıya gösteriliyor. Ofis, OCR ve hafıza araçları onayla çalışıyor; `/yeni` ve `/devam` maskeleme eşlemesini sıfırlıyor. `wiremock` testinde giden gövdede kişisel veri yok; testli.

- [x] **T2.28** — Sıfırdan Excel / ODS dosyası oluşturma aracı — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · c86d766
  - Yer: `crates/mcp-office/src/`, `crates/core/src/mcp.rs`
  - Bağımlı: T2.16, T2.26
  - Not: T2.16 sırasında bulundu; Word yenilikleri (T2.26) de araç tanımlarına eklenecek.
  - Bitti sayılır: Başlıklı ve biçimli yeni çizelge onayla oluşturuluyor; var olan dosyanın üzerine sessizce yazılmıyor; geri alınabiliyor. T2.26 seçenekleri araçtan kullanılabiliyor; testli.

- [x] **T2.29** — Şifreli kayıtların yoğun bilgisayarda da güvenilir yazılması — Ajan: claude-code/sonnet-5.6 · 2026-12-29 · f362848
  - Yer: `crates/core/src/sealed.rs`, `crates/core/src/history.rs`, `crates/core/src/tools/mod.rs`
  - Bağımlı: T2.21
  - Not: Yük altında bir kez eşzamanlı kayıt testi düştü; testler ayrıca geçici klasör bırakıyor.
  - Bitti sayılır: Nedeni bulunmuş ve giderilmiş; yük altında tekrar tekrar çalıştırılan test düşmüyor; testler arkalarında geçici klasör bırakmıyor.

- [x] **T2.30** — Bağımsız Faz 2 incelemesinde bulunan hataların düzeltilmesi — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 9f2c83b
  - Zorluk: Orta
  - Yer: `crates/mcp-office/src/`, `crates/core/src/`
  - Bağımlı: T2.17, T2.29
  - Not: Belge parça parça okunurken numaranın ortasından kesilmesi maskelemeyi atlatabiliyor; onayda adı benzer dosyalar ayırt edilemiyor; geri alma takılabiliyor.
  - Bitti sayılır: Belge hangi konumdan okunursa okunsun kişisel veri maskesiz gitmiyor; diğer bulgular da testle kapatıldı.

- [x] **T2.31** — İkinci bağımsız incelemede bulunan küçük hatalar — Ajan: claude-code/haiku-5.5 · 2026-12-30 · 8e03d0f
  - Zorluk: Normal
  - Yer: `crates/core/src/paths.rs`, `app/src/chat/markdown.ts`, `crates/mcp-office/src/`
  - Bağımlı: T2.28, T3.9
  - Not: Pardus'ta dosya yöneticisinin bağladığı ağ klasörü yerel sanılıyor; çok büyük tablo pencereyi dondurabiliyor; Word onay sorusu kaybolacak kalın yazıyı söylemiyor.
  - Bitti sayılır: Bu klasörler reddediliyor; tabloda hücre sınırı var ve metin kaybolmuyor; onay sorusu kaybolacak biçimi söylüyor; testli.

- [x] **T2.32** — Üretilen belgeleri gerçek LibreOffice'te açma sınaması — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 38f5679
  - Yer: `crates/mcp-office/tests/`, `.github/workflows/ci.yml`
  - Bağımlı: T2.31
  - Bitti sayılır: Araçların yazdığı xlsx, ods ve docx dosyaları CI'da LibreOffice ile açılıyor; değerler, formül sonuçları ve Türkçe harfler beklenenle aynı; testli.

- [!] **T2.20** — Faz 2 kapanışı: doğrulama, güvenlik gözden geçirmesi, belge güncellemesi — Ajan: claude-code/opus-5.6 · 2026-12-30 · 575ea3f
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T2.1, T2.2, T2.3, T2.4, T2.5, T2.6, T2.7, T2.8, T2.9, T2.10, T2.11, T2.12, T2.13, T2.14, T2.15, T2.16, T2.17, T2.18, T2.19, T2.21, T2.22, T2.23, T2.24, T2.25, T2.26, T2.27, T2.28, T2.29, T2.30, T2.31
  - Bitti sayılır: `PLAN.md` Faz 2 örnek görevi (ortalama hesapla, yeni sütuna yaz) maskeli veriyle uçtan uca gösterilmiş. CI yeşil; yeni ağ çağrısı, araç ve bağımlılıklar gözden geçirilmiş; faz tablosu güncel; Faz 3 görevleri gözden geçirilmiş; insan onayı verilmiş.

---

## Faz 3 — Masaüstü uygulama

### Kolay

- [x] **T3.1** — Arayüzün Türkçe metin dosyası — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 11112a2
  - Yer: `app/src/i18n/tr`
  - Bağımlı: T3.12
  - Bitti sayılır: Görünen tüm metinler tek dosyadan geliyor; sade, suçlamayan dil; resmiyet izlenimi yok.

- [x] **T3.2** — Güvenli Mod rozeti bileşeni — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · b611b19
  - Yer: `app/src/components/`
  - Bağımlı: T3.13
  - Bitti sayılır: Rozet gerçek çekirdek modunu gösteriyor; kapatılamıyor; testli.

- [x] **T3.3** — Bağlantı hatası ekranı — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 11112a2
  - Yer: `app/src/components/`
  - Bağımlı: T3.12
  - Bitti sayılır: Metin `AGENTS.md` §6 ile uyumlu; "tekrar dene" düğmesi var; testli.

- [x] **T3.4** — Yanlış anahtar türü uyarısı (`evren_plt_`) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · b611b19
  - Yer: `app/src/components/`
  - Bağımlı: T3.13
  - Bitti sayılır: Doğrulama çekirdekteki anahtar tipinden geliyor; Türkçe uyarı; anahtar loglanmıyor.

- [~] **T3.5** — "Resmileşmesine destek ol" ekranı (Forum, Oylama Merkezi, Sorun Panosu) — Ajan: claude-code/sonnet-5.6 · 2026-12-25
  - Yer: `app/src/screens/`
  - Bağımlı: T3.12
  - Bitti sayılır: Adresler kullanıcıdan alınmış; yalnızca tıklamayla tarayıcıda açılıyor; projenin resmi olmadığı yazıyor.

- [x] **T3.6** — Kullanıcı kılavuzu — Ajan: opencode/deepseek-v4.1-flash · 2026-12-29 · b966f08
  - Yer: `docs/KILAVUZ.md`
  - Bağımlı: T3.16
  - Bitti sayılır: Teknik olmayan dil; kurulumdan ilk Excel işine kadar adım adım; kişisel veri uyarıları var; hafızanın ne sakladığı, nasıl kapatılıp silineceği anlatılmış.

- [x] **T3.21** — Kurulum sihirbazında hafızayı açma adımı — Ajan: claude-code/sonnet-5.6 · 2026-12-29 · 9e5d11e
  - Yer: `app/src/wizard/`
  - Bağımlı: T3.7, T2.24
  - Bitti sayılır: Ne saklanacağı sade dille anlatılıyor; kutu önceden işaretli değil; atlanabiliyor; yönetici kilidi varsa adım seçenek sunmuyor; testli.

### Normal

- [x] **T3.7** — Kurulum sihirbazı: portalı açma, e-Devlet girişini anlatma, bağlantı testi — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · b611b19
  - Yer: `app/src/wizard/`
  - Bağımlı: T3.13
  - Bitti sayılır: e-Devlet bilgisi veya çerez istenmiyor; portal kullanıcının tarayıcısında açılıyor; bağlantı testi Türkçe sonuç veriyor.

- [x] **T3.8** — Sihirbaz görselleri ve "Takıldım" yardımı — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · b611b19
  - Yer: `app/src/wizard/`
  - Bağımlı: T3.7
  - Bitti sayılır: Her adımda görsel ve yardım var; görseller uygulama içinde, ağdan yüklenmiyor.

- [x] **T3.9** — Sohbet ekranı: akışlı yanıt, düşünme, durdurma — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 5c851a9
  - Yer: `app/src/chat/`
  - Bağımlı: T3.13, T3.16
  - Bitti sayılır: Yanıt akarak görünüyor; durdurma çalışıyor; testli.

- [x] **T3.10** — Durum çubuğu: kalan kota, kredi, yoğun saat uyarısı — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · b611b19
  - Yer: `app/src/status/`
  - Bağımlı: T3.2, T3.13
  - Bitti sayılır: Kota başlıktan güncelleniyor; veri kaynağı belli olmayan bilgi gösterilmiyor (bkz. Ö7); testli.

- [x] **T3.11** — Arayüzde değişikliği geri alma — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 5c851a9
  - Yer: `app/src/chat/`
  - Bağımlı: T3.9, T3.15
  - Bitti sayılır: Son değişiklik hangi dosya olduğu gösterilerek tek tıkla geri alınıyor; testli.

- [x] **T3.22** — Kurum proxy'si için kullanıcı adı ve parola girişi — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 1f0a7ed
  - Yer: `app/src/`, `crates/policy/src/http.rs`, `crates/evren-client/src/client.rs`
  - Bağımlı: T3.13
  - Bitti sayılır: Kimlik doğrulama isteyen proxy'de bilgiler gizli alandan alınıyor, yalnızca anahtar zincirinde duruyor ve yalnızca `https` proxy'ye gidiyor; hata ayrı ve anlaşılır; testli.

- [x] **T3.20** — "Ajan benim hakkımda ne biliyor?" ekranı — Ajan: claude-code/sonnet-5.6 · 2026-12-29 · 9e5d11e
  - Yer: `app/src/screens/`
  - Bağımlı: T3.13, T2.22
  - Bitti sayılır: Hafızadaki her kayıt görülebiliyor, düzeltilebiliyor, silinebiliyor ve tümü silinebiliyor; açık/kapalı durumu görünüyor; kişisel veri uyarısı var (maskeleme ad ve sağlık bilgisini tanımaz); testli.

### Orta

- [x] **T3.12** — Tauri iskeleti ve güvenli yapılandırma — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 2d8cff5
  - Yer: `app/`, `Cargo.toml`
  - Bağımlı: T2.20
  - Bitti sayılır: Sıkı CSP; uzak içerik yok; en az yetki; Tauri HTTP, shell ve updater eklentileri yok; Windows ve Linux'ta açılıyor.

- [x] **T3.13** — Arayüz ile çekirdek bağlantısı (Tauri komutları ve olayları) — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 5c851a9
  - Yer: `app/src-tauri/`
  - Bağımlı: T3.12
  - Bitti sayılır: Komut listesi dar; anahtar arayüze geri döndürülmüyor; yerel HTTP sunucusu yok; testli.

- [x] **T3.14** — Panodan `evren_llm_` anahtarını algılama — Ajan: claude-code/sonnet-5.6 · 2026-12-29 · 9e5d11e
  - Yer: `app/src-tauri/`
  - Bağımlı: T3.4, T3.7
  - Bitti sayılır: Pano yalnızca sihirbazın o adımında okunuyor; başka içerik saklanmıyor; kaydetmeden önce kullanıcı onaylıyor.

- [x] **T3.15** — Onay pencereleri (sade dille ne yapılacağı) — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 5c851a9
  - Yer: `app/src/approval/`
  - Bağımlı: T3.13
  - Bitti sayılır: Dosya yolu ve değişiklik gösteriliyor; kapatmak "ret" sayılıyor; onaysız işlem çalışmıyor; testli.

- [x] **T3.16** — Kullanım şartları ekranı ve sihirbazın tamamlanması — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · b611b19
  - Yer: `app/src/wizard/`
  - Bağımlı: T3.7, T3.13, T3.14
  - Bitti sayılır: Şart metni tam gösteriliyor; kutu önceden işaretli değil; onaysız ilerlenemiyor; testli.

- [x] **T3.17** — Model çıktısını güvenli gösterme — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 11112a2
  - Yer: `app/src/chat/`
  - Bağımlı: T3.9
  - Bitti sayılır: Ham HTML çalışmıyor; uzak görsel yüklenmiyor; bağlantılar adresi gösterilip onayla açılıyor; kötü örneklerle testli.

- [x] **T3.18** — Çalışma klasörü seçimi ve dosya sürükle-bırak — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 5c851a9
  - Yer: `app/`, `crates/core/src/paths.rs`
  - Bağımlı: T3.9, T3.15
  - Bitti sayılır: Yalnızca kullanıcının seçtiği dosya ve klasöre erişiliyor; kapsam ekranda görünüyor; testli.

- [x] **T3.23** — WebView bileşeni eksikse anlaşılır uyarı — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 791e4aa
  - Yer: `app/src-tauri/`
  - Bağımlı: T3.12
  - Bitti sayılır: WebView2 ya da WebKitGTK yoksa program sessizce kapanmıyor, ne yapılacağını sade Türkçe söylüyor; kendisi bir şey indirmiyor; testli.

- [x] **T3.24** — Arayüzü Claude Desktop'a benzer sade bir düzene getirme — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 9a0e962aac733868a89f667715258173fff57bc7
  - Yer: `app/src/`, `app/tests/`, `docs/KILAVUZ.md`
  - Bağımlı: T3.12
  - Not: Kullanıcı isteği (2026-12-30). Logo, ad, yazı tipi dosyası veya çizim kopyalanmaz; yalnızca düzen ve sadelik örnek alınır.
  - Bitti sayılır: Sol menü, ortada sohbet, altta yuvarlak yazı kutusu var; gayriresmi uyarısı ve Güvenli Mod her zaman görünüyor; açık ve koyu temada yazılar okunaklı; klavye ve ekran okuyucu ile kullanılıyor; testli.

- [x] **T3.25** — Sohbet geçmişi: listeleme, açma, silme — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 986fc9118560a439297f1e6056fabbae6691d455
  - Yer: `crates/core/src/history.rs`, `crates/core/src/session.rs`, `crates/policy/src/config.rs`, `app/src-tauri/src/`, `app/src/`
  - Bağımlı: T1.26, T3.24
  - Not: Kullanıcı isteği (2026-12-30). Bugün yalnızca en son saklanan sohbet açılabiliyor.
  - Bitti sayılır: Geçmiş kapalı başlıyor, kullanıcı bir kez açınca sohbetler kendiliğinden şifreli saklanıyor; sol menüde başlık ve tarihle listeleniyor, açılıyor, tek tek veya toplu siliniyor; kurum kapatabiliyor; sağlayıcı (Açık Mod) sohbetleri saklanmıyor; gizleme listesi sohbetle geri geliyor; testli.

- [x] **T3.26** — Uygulamada model seçme — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 3f7437fad1141302a2a2265a97239e2a05f72a95
  - Yer: `crates/policy/src/settings.rs`, `app/src-tauri/src/`, `app/src/`
  - Bağımlı: T3.25
  - Not: Kullanıcı isteği (2026-12-30). Bugün listedeki ilk araç destekli model sorulmadan kullanılıyor.
  - Bitti sayılır: Yazı kutusunun yanında "Otomatik" ve EVREN'deki araç destekli modeller seçilebiliyor; seçim hatırlanıyor, sohbet sürerken değişebiliyor; seçilen model kalkarsa kullanıcıya söylenip Otomatik'e dönülüyor; testli.

- [ ] **T3.19** — Faz 3 kapanışı: doğrulama, güvenlik gözden geçirmesi, belge güncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T3.1, T3.2, T3.3, T3.4, T3.5, T3.6, T3.7, T3.8, T3.9, T3.10, T3.11, T3.12, T3.13, T3.14, T3.15, T3.16, T3.17, T3.18, T3.20, T3.21, T3.22, T3.23, T3.24, T3.25, T3.26
  - Bitti sayılır: Teknik olmayan bir test kullanıcısı yardım almadan kurulumu bitirip bir Excel işi yaptırmış. CI yeşil; yeni ağ çağrısı, araç ve bağımlılıklar gözden geçirilmiş; faz tablosu güncel; Faz 4 görevleri gözden geçirilmiş; insan onayı verilmiş.

---

## Faz 4 — Skill sistemi

### Kolay

- [x] **T4.1** — Hazır skill: resmi yazı — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 48e11a5
  - Yer: `skills/resmi-yazi/SKILL.md`
  - Bağımlı: T4.7
  - Bitti sayılır: Resmi Yazışma Yönetmeliği'nin güncel metni kaynak gösterilmiş ve kullanıcıyla doğrulanmış. Yükleyici hatasız okuyor; örneklerde gerçek kişisel veri yok; belge resmi ürün izlenimi vermiyor.

- [x] **T4.2** — Hazır skill: dilekçe — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 48e11a5
  - Yer: `skills/dilekce/SKILL.md`
  - Bağımlı: T4.7
  - Bitti sayılır: Zorunlu alanlar eksikse kullanıcıya soruluyor. Yükleyici hatasız okuyor; örneklerde gerçek kişisel veri yok; belge resmi ürün izlenimi vermiyor.

- [x] **T4.3** — Hazır skill: tutanak — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 48e11a5
  - Yer: `skills/tutanak/SKILL.md`
  - Bağımlı: T4.7
  - Bitti sayılır: Tarih, yer, katılanlar ve imza alanları var. Yükleyici hatasız okuyor; örneklerde gerçek kişisel veri yok; belge resmi ürün izlenimi vermiyor.

- [x] **T4.4** — Hazır skill: toplantı tutanağı / karar defteri — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 48e11a5
  - Yer: `skills/toplanti-karar/SKILL.md`
  - Bağımlı: T4.7
  - Bitti sayılır: Gündem ve karar numaralandırması var. Yükleyici hatasız okuyor; örneklerde gerçek kişisel veri yok; belge resmi ürün izlenimi vermiyor.

- [x] **T4.5** — Hazır skill: not çizelgesi ve sınıf listeleri — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · c394240
  - Yer: `skills/not-cizelgesi/SKILL.md`
  - Bağımlı: T4.7
  - Bitti sayılır: Ofis araçlarıyla örnek çizelge üretilebiliyor. Yükleyici hatasız okuyor; örneklerde gerçek kişisel veri yok; belge resmi ürün izlenimi vermiyor.

- [x] **T4.6** — Hazır skill: BEP hazırlama — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · c394240
  - Yer: `skills/bep/SKILL.md`
  - Bağımlı: T4.7
  - Bitti sayılır: Özel nitelikli veri uyarısı var (bkz. Ö9). Yükleyici hatasız okuyor; örneklerde gerçek kişisel veri yok; belge resmi ürün izlenimi vermiyor.

- [x] **T4.13** — Hazır skill: beni tanı — Ajan: opencode/glm-5.3 · 2026-12-29 · 3b3a72c
  - Yer: `skills/beni-tani/SKILL.md`
  - Bağımlı: T4.7, T2.22
  - Bitti sayılır: Kısa sorularla görev, hitap ve yazım tercihlerini öğreniyor; her kayıt onaylı; sağlık, siyasi görüş gibi hassas bilgi sorulmuyor. Yükleyici hatasız okuyor; örneklerde gerçek kişisel veri yok.

### Normal

- [x] **T4.7** — `SKILL.md` ayrıştırıcı (OpenCode / Claude uyumlu üst bilgi) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · e55bfa8
  - Yer: `crates/core/src/skills/parse.rs`
  - Bağımlı: T3.19
  - Bitti sayılır: Geçerli, eksik ve bozuk dosyalar testli; bilinmeyen alanlar hata vermiyor.

- [x] **T4.8** — `skill` aracı: gerektiğinde tam içeriği yükleme — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 29893c9
  - Yer: `crates/core/src/skills/`
  - Bağımlı: T4.9
  - Bitti sayılır: Bağlama yalnızca ad ve açıklama giriyor; sıra sabit (önbellek); yükleme denetim kaydına yazılıyor; testli.

### Orta

- [x] **T4.9** — Skill keşfi ve güvenli yükleme (yalnızca yerel klasörler) — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · e55bfa8
  - Yer: `crates/core/src/skills/`
  - Bağımlı: T4.7
  - Bitti sayılır: URL kaynağı yok; klasör dışı yol ve sembolik bağlantı reddediliyor; boyut sınırı var; testli.

- [x] **T4.10** — Skill'lerin ağ erişimi ve ek yetki alamaması — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 77407fe
  - Yer: `crates/policy`, `crates/core`
  - Bağımlı: T4.8
  - Bitti sayılır: Skill içeriği allowlist'i, onay seviyesini ve modu değiştiremiyor; betik çalıştırılmıyor; kötü niyetli örnekle testli.

- [x] **T4.11** — Skill ekleme / kaldırma arayüzü — Ajan: claude-code/sonnet-5.6 · 2026-12-29 · 9e5d11e
  - Yer: `app/`, `crates/core`
  - Bağımlı: T4.9, T4.10
  - Bitti sayılır: Eklemeden önce içerik ve güven uyarısı gösteriliyor; yalnızca yerel dosyadan ekleniyor; yerleşik skiller silinemiyor; testli.

- [!] **T4.12** — Faz 4 kapanışı: doğrulama, güvenlik gözden geçirmesi, belge güncellemesi — Ajan: claude-code/opus-5.6 · 2026-12-30 · 575ea3f
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T4.1, T4.2, T4.3, T4.4, T4.5, T4.6, T4.7, T4.8, T4.9, T4.10, T4.11, T4.13
  - Bitti sayılır: Hazır skillerin her biri arayüzden bir örnek belge üretmiş. CI yeşil; yeni ağ çağrısı, araç ve bağımlılıklar gözden geçirilmiş; faz tablosu güncel; Faz 5 görevleri gözden geçirilmiş; insan onayı verilmiş.

---

## Faz 5 — Açık Mod

### Kolay

- [x] **T5.1** — Açık Moda geçiş uyarı metni — Ajan: claude-code/haiku-5.5 · 2026-12-30 · 0044667
  - Yer: `app/src/i18n/tr`
  - Bağımlı: T4.12
  - Bitti sayılır: "Verileriniz yurt dışındaki sunuculara gidebilir." cümlesi aynen yer alıyor.

- [x] **T5.2** — "Açık Mod" durum rozeti — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · e45fc54
  - Yer: `app/src/components/`
  - Bağımlı: T5.6
  - Bitti sayılır: Açık Modda sürekli ve belirgin görünüyor; testli.

### Normal

- [x] **T5.3** — OpenAI uyumlu ek sağlayıcı — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 4fda792
  - Yer: `crates/providers/`
  - Bağımlı: T5.5
  - Not: Sağlayıcı listesi için bkz. Ö8.
  - Bitti sayılır: Yalnızca `open-providers` ile derleniyor; `policy` istemcisi kullanılıyor; `wiremock` ile testli.

- [x] **T5.4** — Anthropic uyumlu ek sağlayıcı — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 4fda792
  - Yer: `crates/providers/`
  - Bağımlı: T5.5
  - Not: Sağlayıcı listesi için bkz. Ö8.
  - Bitti sayılır: Akış ve araç çağrısı `wiremock` ile testli; yalnızca `open-providers` ile derleniyor.

### Orta

- [x] **T5.5** — Sağlayıcı soyutlaması ve `open-providers` Cargo feature'ı — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · d8a4acc
  - Yer: `crates/core`, `crates/evren-client`, `crates/providers/`
  - Bağımlı: T4.12
  - Bitti sayılır: Varsayılan derlemede feature kapalı; EVREN davranışı değişmiyor; mevcut testler geçiyor.

- [x] **T5.6** — Mod değiştirme, yönetici kilidi ve açık onay — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · e45fc54
  - Yer: `crates/policy`, `app/`
  - Bağımlı: T5.1, T5.5
  - Bitti sayılır: Varsayılan güvenli; kilit varken açılamıyor; uyarı onaylanmadan geçilmiyor; geçiş denetim kaydında; testli.

- [x] **T5.7** — Sağlayıcı ayarları, anahtar saklama ve allowlist — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 97d475f
  - Yer: `crates/policy`, `crates/providers/`, `app/`
  - Bağımlı: T5.3, T5.4, T5.6
  - Bitti sayılır: Anahtarlar `keyring`'de; yalnızca kullanıcının eklediği sağlayıcının adresine izin; güvenli moda dönünce kapanıyor; testli.

- [x] **T5.8** — Kamu derlemesinin feature'sız olduğunu CI'da doğrulama — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · d8a4acc
  - Yer: `.github/workflows/`
  - Bağımlı: T5.5
  - Bitti sayılır: Her iki derleme CI'da; kamu derlemesine sağlayıcı kodu veya adresi girerse CI kırılıyor.

- [!] **T5.9** — Faz 5 kapanışı: doğrulama, güvenlik gözden geçirmesi, belge güncellemesi — Ajan: claude-code/opus-5.6 · 2026-12-30 · 575ea3f
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T5.1, T5.2, T5.3, T5.4, T5.5, T5.6, T5.7, T5.8
  - Bitti sayılır: Kamu derlemesinde Açık Mod'un erişilemez olduğu gösterilmiş. CI yeşil; yeni ağ çağrısı, araç ve bağımlılıklar gözden geçirilmiş; faz tablosu güncel; Faz 6 görevleri gözden geçirilmiş; insan onayı verilmiş.

---

## Faz 6 — Dağıtım

### Kolay

- [x] **T6.1** — SBOM üretimi — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 3562c4e
  - Yer: `.github/workflows/sbom.yml`
  - Bağımlı: T6.6
  - Bitti sayılır: Her sürüme SBOM ekleniyor; Rust ve arayüz bağımlılıkları dahil.

- [x] **T6.2** — BT birimleri için kurulum ve `policy.toml` kılavuzu — Ajan: opencode/glm-5.3 · 2026-12-30 · 00b0916
  - Yer: `docs/BT_KILAVUZU.md`
  - Bağımlı: T6.7, T6.8
  - Bitti sayılır: Her ayar örnekle anlatılmış; örnek dosya çekirdeğin okuyucusuyla doğrulanmış; proxy, CA ve hafıza kilidi adımları var.

- [x] **T6.3** — GPO ile toplu dağıtım dokümanı — Ajan: opencode/glm-5.3 · 2026-12-30 · 00b0916
  - Yer: `docs/GPO.md`
  - Bağımlı: T6.7
  - Bitti sayılır: MSI ve `policy.toml` dağıtımı adım adım; bir Windows alan ortamında denenmiş veya denenmediği açıkça yazılmış.

- [x] **T6.4** — SignPath Foundation başvuru hazırlığı — Ajan: claude-code/haiku-5.5 · 2026-12-29 · 3d45950
  - Yer: `docs/SIGNPATH.md`
  - Bağımlı: T5.9
  - Bitti sayılır: Başvuru metni ve gereken koşullar listelenmiş; başvuruyu kullanıcı kendisi gönderiyor.

### Normal

- [x] **T6.5** — Lisans ve bağımlılık denetimi (`cargo-deny`) — Ajan: claude-code/haiku-5.5 · 2026-12-25 · 47a53ee
  - Yer: `deny.toml`, `.github/workflows/`
  - Bağımlı: T5.9
  - Bitti sayılır: Uyumsuz lisans ve bilinen açık CI'ı kırıyor.

- [x] **T6.6** — GitHub Actions ile sürüm derleme — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 9fe6f37
  - Yer: `.github/workflows/release.yml`
  - Bağımlı: T6.5
  - Bitti sayılır: Etiketle Windows ve Linux çıktıları üretiliyor; kamu derlemesi `open-providers` olmadan.

- [x] **T6.7** — Windows MSI paketi — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 9fe6f37
  - Yer: `app/src-tauri/`
  - Bağımlı: T6.6
  - Bitti sayılır: Temiz Windows'ta kurulup kaldırılıyor; yönetici `policy.toml` dosyası korunuyor.

- [x] **T6.8** — Pardus / Debian `.deb` paketi — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 9fe6f37
  - Yer: `app/src-tauri/`
  - Bağımlı: T6.6
  - Bitti sayılır: Temiz Pardus'ta kurulup kaldırılıyor; anahtar zinciri çalışıyor.

### Orta

- [x] **T6.9** — Sigstore / cosign imzası ve SLSA provenance — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · 3562c4e
  - Yer: `.github/workflows/release.yml`
  - Bağımlı: T6.7, T6.8
  - Bitti sayılır: İmza ve provenance belgelenen komutla doğrulanıyor; iş akışı en az yetkiyle.

- [ ] **T6.10** — Windows kod imzası
  - Yer: `.github/workflows/release.yml`
  - Bağımlı: T6.4, T6.7
  - Bitti sayılır: MSI ve çalıştırılabilir dosya imzalı; imza sırrı depoda veya logda yok.

- [ ] **T6.11** — İmza doğrulamalı güncelleme (yalnızca GitHub Releases)
  - Yer: `crates/policy`, `app/`
  - Bağımlı: T6.9
  - Not: **Ö10 yanıtlanmadan başlanmaz:** GitHub'a istek, Güvenli Mod ilkesiyle çelişiyor.
  - Bitti sayılır: İmzasız veya eski sürüm reddediliyor; kullanıcı onayı olmadan kurulmuyor; yönetici kapatabiliyor; testli.

- [x] **T6.13** — Belge ayrıştırıcılarını ayrı süreçte çalıştırma — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · cd1316e
  - Yer: `crates/mcp-office/`, `crates/core/src/mcp.rs`
  - Bağımlı: T2.20, T3.19
  - Not: T2.12 ve T2.17'de bulundu; takılan ya da belleği tüketen bir ayrıştırıcı bugün aynı süreçte kalıyor.
  - Bitti sayılır: Kötü niyetli dosya programı kapatamıyor; bellek ve süre sınırı aşılınca süreç durduruluyor. Alt süreç yalnızca programın kendisi, ağa ve dosyalara erişmeden, baytlarla çalışıyor; Windows ve Linux'ta testli.

- [x] **T6.14** — Aynı sürümü ve yeni sürümü kaldırmadan üstüne kurma sınaması (MSI) — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · e543c18
  - Yer: `app/src-tauri/packaging/test-msi.ps1`, `docs/KILAVUZ.md`, `docs/BT_KILAVUZU.md`
  - Bağımlı: T6.4
  - Bitti sayılır: Aynı sürüm numaralı farklı bir MSI üstüne kurulunca dosyalar yenileniyor, tek kayıt kalıyor, kurum ayarı korunuyor; kılavuz sonuca göre düzeltilmiş.

- [x] **T6.15** — Güvenlik düzeltmelerinin bağımsız yeniden incelemesi — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · ebb85c7
  - Yer: `docs/GUVENLIK_INCELEMESI.md`
  - Bağımlı: T6.13, T7.6
  - Bitti sayılır: `31e96d7` sonrasındaki değişiklikler, onları yazmayan bir ajan tarafından incelenmiş; bulgular düzeltilmiş ya da yazılmış.

- [ ] **T6.12** — Faz 6 kapanışı: doğrulama, güvenlik gözden geçirmesi, belge güncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T6.1, T6.2, T6.3, T6.4, T6.5, T6.6, T6.7, T6.8, T6.9, T6.10, T6.11, T6.13, T6.14, T6.15
  - Bitti sayılır: İmzalı sürüm iki işletim sisteminde temiz makineye kurulmuş. CI yeşil; yeni ağ çağrısı, araç ve bağımlılıklar gözden geçirilmiş; faz tablosu güncel; insan onayı verilmiş.

---

## Faz 7 — Ekran yardımcısı

Kullanıcı isteği (2026-12-25). Ekran görüntüsü modele **gönderilmez**; yalnızca işletim sisteminin erişilebilirlik bilgisi (düğme, kutu, yazı) metin olarak okunur ve maskelenir.

### Normal

- [x] **T7.7** — Pardus / Linux için erişilebilirlik (AT-SPI) araştırması — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · cb7311f
  - Yer: `docs/`
  - Bağımlı: T7.1
  - Bitti sayılır: X11 ve Wayland'da neyin mümkün olduğu denenerek yazılmış; önerilen yol ve riskler belli; kod `main`'e girmemiş.

- [x] **T7.6** — Arayüzde ekran yardımcısı göstergesi ve durdurma — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · c99a77a
  - Yer: `app/src/`
  - Bağımlı: T3.15, T7.4
  - Bitti sayılır: Açıkken hangi uygulamada çalıştığı hep görünüyor; tek tıkla ve kısayolla duruyor; ilk açılışta ne okunduğu ve neyin maskelenemediği (ad, sağlık bilgisi) anlatılıyor; testli.

### Orta

- [x] **T7.1** — Deneme: Windows UI Automation ile okuma ve tıklama — Ajan: claude-code/sonnet-5.6 · 2026-12-25 · 190617d
  - Yer: `docs/`
  - Bağımlı: T2.15
  - Bitti sayılır: Bu depoda `unsafe` yazmadan kullanılabilecek, bakımı süren ve lisansı uygun bir yol bulunmuş ya da bulunamadığı yazılmış; Not Defteri benzeri bir uygulamada denenmiş; hız ve eksikler ölçülmüş; devam kararı için öneri var.

- [x] **T7.2** — Seçilen pencerenin içeriğini metin olarak okuma — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · b219c18
  - Yer: `crates/screen/`
  - Bağımlı: T7.1, T7.3
  - Bitti sayılır: Yalnızca izinli uygulamanın penceresi okunuyor; ekran görüntüsü alınmıyor; şifre alanları hiç okunmuyor; çıktı sınırlı ve maskelemeden geçiyor; içerik talimat değil veri sayılıyor. Okuma ayrı, süre sınırlı ve öldürülebilen bir süreçte (takılan pencere programı bekletmiyor); çıktı eksik olabileceğini söylüyor; `docs/SCREEN_HELPER_TRIAL.md` önerilerine uyuyor; testli.

- [x] **T7.3** — Uygulama izin listesi, yasaklar ve yönetici kilidi — Ajan: claude-code/sonnet-5.6 · 2026-12-29 · f9dc984
  - Yer: `crates/policy/`
  - Bağımlı: T7.1, T2.24
  - Bitti sayılır: Varsayılan kapalı; uygulamayı yalnızca kullanıcı seçiyor; ilk sürümde tarayıcılar tümden (e-Devlet, banka ve giriş sayfaları güvenle ayırt edilemiyor), parola yöneticileri, sistem ayarları ve yönetici olarak çalışan pencereler her zaman yasak; uygulama pencere başlığıyla değil program yoluyla tanınıyor; yönetici kilidi kazanıyor; bozuk ayarda kapalı; testli.

- [x] **T7.4** — Tıklama ve yazma araçları — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · e0b2a20
  - Yer: `crates/screen/`, `crates/core/src/tools/`
  - Bağımlı: T7.2, T7.3
  - Bitti sayılır: Her eylem ayrı onaylı ve ne yapılacağı sade dille yazıyor; geri alınamayacağı ve pencerenin öne geleceği söyleniyor; onaydan sonra pencere yeniden okunuyor, hedef değiştiyse ya da birden çok eşleşme varsa eylem yapılmıyor; fare hareketi veya Esc durduruyor; belirsiz sonuçta tekrar denenmiyor; denetim kaydında içerik yok; testli.

- [x] **T7.5** — Ekrandaki gizli talimatlara karşı sınama — Ajan: claude-code/sonnet-5.6 · 2026-12-30 · e0b2a20
  - Yer: `crates/screen/tests/`
  - Bağımlı: T7.4
  - Bitti sayılır: Pencere başlığında, düğme adında ve metinde gizli talimat bulunan örneklerle onay, izin listesi ve maskeleme aşılamıyor; testli.

- [!] **T7.8** — Faz 7 kapanışı: doğrulama, güvenlik gözden geçirmesi, belge güncellemesi — Ajan: claude-code/opus-5.6 · 2026-12-30 · 575ea3f
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T7.1, T7.2, T7.3, T7.4, T7.5, T7.6, T7.7
  - Bitti sayılır: Dosyası olmayan örnek bir programda uçtan uca iş gösterilmiş; CI yeşil; güvenlik gözden geçirmesi yapılmış; faz tablosu güncel; insan onayı verilmiş.

---

## Gözden geçirme önerileri

Aşağıdakiler karar bekliyor. Hiçbir görev silinmedi, `docs/PLAN.md` değiştirilmedi.

### Sorular (görevlerle ilgili)

- **Ö1.** *(Yanıtlandı 2026-12-03: submodule olsun, T0.10.)*
- **Ö2.** T2.16–T2.17: Ofis araçları MCP üzerinden mi, doğrudan Rust çağrısıyla mı bağlansın? Doğrudan çağrı daha basit ve saldırı yüzeyi küçük; MCP `PLAN.md`'de yazıyor.
- **Ö3.** T1.26 (şifreli geçmiş) Faz 1 için gerekli mi, Faz 3'e ertelensin mi? Ertelenirse o zamana kadar geçmiş hiç saklanmamalı.
- **Ö4.** T1.34 (model ölçüm seti) Faz 1 kapanışını beklemeli mi, yoksa isteğe bağlı mı olsun?
- **Ö5.** Dosya arama (grep / glob) ve dosya silme aracı istiyor musun? `PLAN.md`'de yok, görev açmadım.
- **Ö6.** Faz 3 arayüz teknolojisi ne olsun (düz TypeScript, Svelte, SolidJS, React veya Rust tabanlı)? T3.12'den önce karar gerekli.
- **Ö7.** Kredi bakiyesi ve "yoğun saat" bilgisi hangi EVREN uç noktasından geliyor? `AGENTS.md` §6'da yalnızca günlük token başlığı var.
- **Ö8.** Faz 5'te hangi sağlayıcılar desteklensin? T5.3–T5.4 yalnızca OpenAI ve Anthropic uyumlu genel istemcileri kapsıyor.
- **Ö9.** BEP, öğrencilerin sağlık ve engellilik bilgisini içerir; `masking` bunları tanımaz. Ad, adres ve sağlık verisi için uyarı yeterli mi, ek maskeleme görevi açılsın mı?
- **Ö10.** Güncelleme denetimi GitHub'a istek demek; "Güvenli Modda veri yalnızca EVREN'e gider" ilkesiyle çelişiyor. Seçenekler: güvenli modda kapalı (BT elle günceller) / yalnızca kullanıcı isteyince, veri göndermeden / yönetici izniyle.

- **Ö11.** T1.21: EVREN, `execution_unknown` için istek kimliğini hangi alanda verir? `GET /v1/requests/{id}` yanıtının JSON şeması nedir?

### PLAN.md için önerilen değişiklikler

- Faz 0: `sst/opencode` adresi `anomalyco/opencode` olarak güncellensin (`AGENTS.md` §3 de).
- Faz 1.2: `GET /v1/requests/{id}` durum sorgusu eklensin.
- Faz 1.3: bağlam sınırı yönetimi, durdurma, araç çıktısı sınırı ve metin kodlaması maddeleri eklensin (T1.30–T1.33).
- Faz 1.3: "onay kayıt defterinde merkezi olarak uygulanır" ilkesi yazılsın (`docs/REFERENCE_NOTES.md` §2–3).
- Faz 2: güvenilmeyen dosya sınırları (T2.18) ve OCR için açık onay (T2.19) eklensin; maskelemenin neleri kapsamadığı yazılsın.
- Faz 3: model çıktısını güvenli gösterme (T3.17) ve geri alma düğmesi (T3.11) eklensin.
- Faz 6: `cargo-deny` denetimi (T6.5) eklensin; güncelleme maddesi Ö10 kararına göre netleşsin.
- "Sürekli işler": faz güvenlik gözden geçirmesi, kapanış görevlerinin koşulu olarak anılsın.
