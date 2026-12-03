# TASKS.md — Görev listesi

Bu dosya, ajanların hangi işi aldığını ve bitirdiğini izlediği listedir. Kurallar `AGENTS.md` → **"Görev akışı"** bölümündedir; görev almadan önce onu oku.

Faz planı `docs/PLAN.md` dosyasındadır. Burada yalnızca aktif faz (Faz 0) ve bir sonraki faz (Faz 1) vardır; sonraki fazların görevleri o faz aktif olunca eklenir. **Faz 1 görevleri, T0.8 `[x]` olmadan alınamaz.**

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

- [ ] **T0.1** — `.gitignore`'a `target/` ekle ve commit edilmiş `target/` klasörünü git takibinden çıkar
  - Yer: `.gitignore` (git index: `target/`)
  - Bağımlı: —
  - Bitti sayılır: `git ls-files target` boş; `cargo test` sonrasında `git status` içinde `target/` görünmüyor. Git geçmişi yeniden yazılmamış, `reference/` değiştirilmemiş.

- [ ] **T0.2** — MIT `LICENSE` dosyası ekle
  - Yer: `LICENSE`
  - Bağımlı: T0.1
  - Bitti sayılır: Standart MIT metni mevcut; telif sahibi adı kullanıcıya sorularak yazılmış.

- [ ] **T0.3** — `README.md` yaz: amaç, "Bu proje resmi değildir" uyarısı, EVREN ile ilişki
  - Yer: `README.md`
  - Bağımlı: T0.1
  - Bitti sayılır: Türkçe ve sade metin; uyarı dosyanın en üstünde görünür; resmiyet izlenimi veren ifade veya logo yok.

- [ ] **T0.4** — `SECURITY.md` yaz: güvenlik açığı bildirme yolu
  - Yer: `SECURITY.md`
  - Bağımlı: T0.1
  - Bitti sayılır: Bildirim kanalı kullanıcıya onaylatılmış (öneri: GitHub private vulnerability reporting); kişisel e-posta izinsiz yazılmamış; açığın herkese açık issue ile bildirilmemesi isteniyor.

- [ ] **T0.5** — `NOTICE` dosyasında OpenCode telif notunu koru
  - Yer: `NOTICE`
  - Bağımlı: T0.6
  - Bitti sayılır: Telif satırı ve MIT izin metni `reference/opencode/LICENSE` dosyasından aynen alınmış; projenin OpenCode'u yalnızca referans aldığı belirtilmiş.

### Normal

- [x] **T0.6** — OpenCode'u `reference/opencode` altına git submodule olarak ekle — Ajan: emre (manuel) · 2026-12-03 · opencode@20828e9
  - Yer: `.gitmodules`, `.gitignore`, `reference/opencode`, `.git/modules/reference/opencode`
  - Bağımlı: T0.1
  - Not: Kullanıcı kararıyla elle kapatıldı. Klasör dolu (`anomalyco/opencode`), ancak submodule kaydı (`.gitmodules`) henüz yok; aşağıdaki ölçütün bu kısmı T0.10'da izleniyor.
  - Bitti sayılır: `git submodule status` tek bir commit'e sabitlenmiş submodule gösteriyor; temiz bir klonda `git submodule update --init` çalışıyor; submodule içeriği değiştirilmemiş; `.gitignore`'daki `/reference/opencode/` satırı kaldırılmış.

- [ ] **T0.7** — GitHub Actions CI: `fmt`, `clippy`, `test`, `cargo audit` (Windows + Linux)
  - Yer: `.github/workflows/ci.yml`
  - Bağımlı: T0.1
  - Bitti sayılır: Boş workspace iki işletim sisteminde de CI'da yeşil; `main` ve `task/**` dallarında çalışıyor; iş akışı izinleri salt okunur; submodule indirilmiyor; gizli anahtar kullanılmıyor.

- [~] **T0.9** — `reference/opencode` inceleme notları ve tüm fazların görev gözden geçirmesi — Ajan: claude-code/sonnet-5.5 · 2026-12-03
  - Yer: `docs/REFERENCE_NOTES.md`, `docs/TASKS.md`, `docs/notes/T0.9.md`, `AGENTS.md`
  - Bağımlı: T0.6
  - Bitti sayılır: Ajan döngüsü, araç sistemi, izinler, MCP, skill yükleyici, oturum saklama, sağlayıcı katmanı ve arayüz dosya yollarıyla anlatılmış; her biri crate ve fazla eşlenmiş; Güvenli Modda taşınmayacaklar listelenmiş; Faz 0–6 görevleri ve öneriler `TASKS.md`'de; `reference/` değiştirilmemiş.

### Orta

- [ ] **T0.8** — Faz 0 kapanışı: doğrula, `PLAN.md` ve `AGENTS.md` faz tablosunu güncelle, Faz 1'i aktif yap
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T0.1, T0.2, T0.3, T0.4, T0.5, T0.6, T0.7
  - Bitti sayılır: `main` üzerinde CI yeşil; Faz 0 kutucukları işaretli; faz tablosunda Faz 0 bitti, Faz 1 "⏳ Aktif"; insan onayı verilmiş.

---

## Faz 1 — Rust çekirdek (arayüzsüz)

### Kolay

- [ ] **T1.1** — İçerikteki `<think>` / `</think>` etiketlerini kaçışlayan fonksiyon
  - Yer: `crates/evren-client/src/escape.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Açılış ve kapanış etiketleri `AGENTS.md` §6'ya uygun kaçışlanıyor; etiketsiz metin değişmiyor; birim testleri var.

- [ ] **T1.2** — `x-evren-daily-remaining-tokens` başlığından kalan kotayı okuma
  - Yer: `crates/evren-client/src/quota.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Geçerli, eksik ve bozuk başlık değerleri testli; hiçbirinde panik yok.

- [ ] **T1.3** — Model veri tipleri ve `capabilities.tools == true` filtresi
  - Yer: `crates/evren-client/src/models.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Örnek JSON ayrıştırılıyor; bilinmeyen alanlar hata vermiyor; `capabilities` eksikse model araç desteksiz sayılıyor; testli.

- [ ] **T1.4** — Hata türleri için sade, suçlamayan Türkçe kullanıcı mesajları
  - Yer: `crates/evren-client/src/messages.rs`
  - Bağımlı: T1.6
  - Bitti sayılır: Her hata türünün mesajı var; bağlantı hatası metni `AGENTS.md` §6 ile birebir aynı; `402` Kredi Merkezi'ne yönlendiriyor; mesajlarda anahtar veya ham yanıt yok; testli.

- [ ] **T1.5** — Sabit sistem istemi
  - Yer: `crates/core/src/prompt.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: İstem her çağrıda bayt bayt aynı (tarih, kullanıcı adı gibi değişken içermiyor); projeyi resmi gibi tanıtmıyor; testli.

### Normal

- [ ] **T1.6** — Hata tipleri: karar `error.code` üzerinden, `Retry-After` ayrıştırma
  - Yer: `crates/evren-client/src/error.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: `AGENTS.md` §6'daki tüm kodlar ve bilinmeyen kod durumu testli; mesaj metnine göre karar veren kod yok; `thiserror` kullanılıyor.

- [ ] **T1.7** — API anahtarı tipi: önek doğrulama ve gizlenmiş `Debug`
  - Yer: `crates/evren-client/src/auth.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: `evren_llm_` kabul, `evren_plt_` ve diğerleri anlaşılır hatayla ret; `Debug` çıktısı ve hata mesajları anahtarı içermiyor; testli.

- [ ] **T1.8** — İstemci temeli ve `/v1/models`, `/v1/models/{id}`, `/v1/quota`
  - Yer: `crates/evren-client/src/`
  - Bağımlı: T1.2, T1.3, T1.6, T1.7, T1.15
  - Bitti sayılır: Tüm istekler `policy` istemcisinden geçiyor; yalnızca tek kimlik başlığı gönderiliyor; üç uç nokta `wiremock` ile testli.

- [ ] **T1.9** — Akıştaki araç çağrısı (tool call) parçalarını birleştirme
  - Yer: `crates/evren-client/src/tool_calls.rs`
  - Bağımlı: T1.20
  - Bitti sayılır: Parçalı argümanlar, birden fazla çağrı ve bozuk JSON testli; eksik çağrı çalıştırılabilir olarak dönmüyor.

- [ ] **T1.10** — Mesaj tipleri, `Tool` arayüzü ve araç kayıt defteri
  - Yer: `crates/core/src/`
  - Bağımlı: T1.17
  - Bitti sayılır: Her araç onay seviyesi belirtmeden kaydedilemiyor; araç tanımları her seferinde aynı sırada ve aynı baytlarla serileştiriliyor; testli.

- [ ] **T1.11** — Okuma araçları: dosya listele, dosya oku
  - Yer: `crates/core/src/tools/`
  - Bağımlı: T1.10, T1.18, T1.23
  - Bitti sayılır: Onay seviyesi "okuma"; klasör dışına erişim reddediliyor; büyük ve ikili dosyalar anlaşılır Türkçe hatayla ele alınıyor; her işlem denetim kaydına yazılıyor; testli.

- [ ] **T1.12** — Dosya anlık görüntüsü ve değişiklikleri geri alma
  - Yer: `crates/core/src/snapshot.rs`
  - Bağımlı: T1.23
  - Bitti sayılır: Değiştirme ve yeni dosya oluşturma geri alınabiliyor; anlık görüntü alınamazsa yazma engelleniyor; testli.

- [ ] **T1.13** — CLI iskeleti: `evren-ajan` ikilisi, `login` ve `chat` alt komutları (boş)
  - Yer: `crates/cli/` (yeni crate; `AGENTS.md` §3 klasör yapısına eklenir)
  - Bağımlı: T0.8
  - Bitti sayılır: `--help` Türkçe; `anyhow` ve `tracing` kurulu; log çıktısı yalnızca yerelde; alt komutlar "henüz hazır değil" diyor; testli.

### Orta

- [ ] **T1.14** — `policy.toml` okuyucu: `secure` (varsayılan) / `open` modu, yönetici kilidi
  - Yer: `crates/policy/src/config.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Windows ve Linux yönetici yolları `cfg` ile ayrılmış; yönetici kilidi her zaman kazanıyor; dosya yoksa mod `secure`; bozuk yönetici dosyası güvenli tarafta kalıyor; testli.

- [ ] **T1.15** — Host allowlist'li tek HTTP istemcisi
  - Yer: `crates/policy/src/http.rs`
  - Bağımlı: T1.14
  - Bitti sayılır: Liste dışı istek ağa çıkmadan reddediliyor; yönlendirmeler de denetleniyor; güvenli modda yalnızca EVREN'e HTTPS; `reqwest` rustls; alt alan adı ve URL hileleri testli.

- [ ] **T1.16** — Kurumsal proxy ve özel CA sertifikası desteği
  - Yer: `crates/policy/src/http.rs`, `crates/policy/src/config.rs`
  - Bağımlı: T1.15
  - Bitti sayılır: Proxy ve CA ayardan okunuyor; sertifika doğrulamasını kapatan seçenek yok; proxy parolası loglanmıyor; allowlist proxy ile de geçerli; testli.

- [ ] **T1.17** — Onay seviyeleri ve onaylayıcı arayüzü
  - Yer: `crates/policy/src/approval.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Okuma otomatik; yazma, silme ve komut kullanıcı onayı istiyor; yanıt yoksa veya hata olursa sonuç "ret"; testli.

- [ ] **T1.18** — Denetim kaydı (zaman, araç, hedef; içerik yok)
  - Yer: `crates/policy/src/audit.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: Kayıt yalnızca yerel ve ekleme biçiminde; kayıt tipinde içerik alanı yok; hedefteki satır sonu karakterleri sahte kayıt üretemiyor; testli.

- [ ] **T1.19** — Kullanım şartları akışı: status → text → kullanıcı onayı → accept
  - Yer: `crates/evren-client/src/terms.rs`
  - Bağımlı: T1.8
  - Bitti sayılır: Açık kullanıcı onayı olmadan `accept` çağrılamıyor; onaylanan sürüm numarası gönderiliyor; ret ve sürüm değişikliği `wiremock` ile testli.

- [ ] **T1.20** — `/v1/chat/completions` SSE istemcisi
  - Yer: `crates/evren-client/src/chat.rs`, `crates/evren-client/src/sse.rs`
  - Bağımlı: T1.1, T1.8
  - Bitti sayılır: `reasoning` ve `reasoning_content` okunuyor; `:` satırları atlanıyor; okuma zaman aşımı en az 120 sn; düşünen modellerde `max_tokens` en az 2048; bölünmüş parçalar, kopan akış ve `<think>` kaçışı testli.

- [ ] **T1.21** — Tekrar deneme kuralları ve `GET /v1/requests/{id}` durum sorgusu
  - Yer: `crates/evren-client/src/retry.rs`
  - Bağımlı: T1.8, T1.20
  - Bitti sayılır: `429` `Retry-After` kadar bekliyor; `model_capacity_exhausted` / `service_busy` sınırlı sayıda deneniyor; `execution_unknown` asla otomatik tekrar edilmiyor; testli.

- [ ] **T1.22** — `keyring` ile API anahtarı saklama
  - Yer: `crates/evren-client/src/keystore.rs`
  - Bağımlı: T1.7
  - Bitti sayılır: Kaydet, oku, sil çalışıyor; anahtar zinciri yoksa düz dosyaya düşülmüyor, Türkçe hata veriliyor; testler gerçek anahtar zincirine yazmıyor.

- [ ] **T1.23** — Çalışma klasörü sınırı (güvenli yol çözümleme)
  - Yer: `crates/core/src/paths.rs`
  - Bağımlı: T0.8
  - Bitti sayılır: `..`, mutlak yol, sembolik bağlantı / junction ve Windows özel yolları (UNC, aygıt adları) ile klasör dışına çıkılamıyor; Windows ve Linux için testli.

- [ ] **T1.24** — Yazma araçları: dosya yaz, dosya düzenle
  - Yer: `crates/core/src/tools/`
  - Bağımlı: T1.11, T1.12, T1.17, T1.18
  - Bitti sayılır: Onaysız yazma mümkün değil; yazmadan önce anlık görüntü alınıyor; klasör dışı reddediliyor; denetim kaydında içerik yok; testli.

- [ ] **T1.25** — Ajan döngüsü: mesaj → model → araç çağrısı → onay → çalıştırma → sonuç → model
  - Yer: `crates/core/src/agent.rs`
  - Bağımlı: T1.5, T1.9, T1.10, T1.17, T1.18, T1.21
  - Bitti sayılır: Sahte model ile uçtan uca test; reddedilen araç çalışmıyor ve modele bildiriliyor; tur sınırı var; sistem istemi ve araç tanımları turlar arasında aynı.

- [ ] **T1.26** — Oturum geçmişi: yerel ve şifreli
  - Yer: `crates/core/src/history.rs`
  - Bağımlı: T1.10, T1.22
  - Bitti sayılır: Diskte düz metin yok (testle doğrulanmış); şifre anahtarı anahtar zincirinde; kurcalanmış dosya reddediliyor; kullanılan şifreleme kütüphanesi gerekçesiyle belirtilmiş.

- [ ] **T1.27** — CLI `login`: anahtar girişi, şartların gösterilmesi ve onayı
  - Yer: `crates/cli/src/`
  - Bağımlı: T1.4, T1.13, T1.19, T1.22
  - Bitti sayılır: Anahtar ekranda görünmüyor; yanlış anahtar türünde Türkçe uyarı; şartlar yalnızca kullanıcı açıkça onaylarsa kabul ediliyor; `wiremock` ile testli.

- [ ] **T1.28** — CLI `chat`: akışlı sohbet, onay soruları, geri alma
  - Yer: `crates/cli/src/`
  - Bağımlı: T1.24, T1.25, T1.26, T1.27
  - Bitti sayılır: Seçilen klasörde dosya okunup onayla düzenlenebiliyor ve geri alınabiliyor; yalnızca araç destekli modeller kullanılıyor; kalan kota gösteriliyor; `wiremock` ile testli.

- [ ] **T1.29** — Faz 1 kapanışı: uçtan uca doğrulama ve belge güncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - Bağımlı: T1.1, T1.2, T1.3, T1.4, T1.5, T1.6, T1.7, T1.8, T1.9, T1.10, T1.11, T1.12, T1.13, T1.14, T1.15, T1.16, T1.17, T1.18, T1.19, T1.20, T1.21, T1.22, T1.23, T1.24, T1.25, T1.26, T1.27, T1.28
  - Bitti sayılır: `PLAN.md`'deki Faz 1 "bitti sayılır" maddeleri tek tek gösterilmiş (gerçek EVREN denemesini kullanıcı kendi anahtarıyla yapar); CI yeşil; faz tablosu güncel; Faz 2 görevleri eklenmiş; insan onayı verilmiş.
