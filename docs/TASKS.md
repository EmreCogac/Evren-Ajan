# TASKS.md â€” GÃ¶rev listesi

Bu dosya, ajanlarÄ±n hangi iÅŸi aldÄ±ÄŸÄ±nÄ± ve bitirdiÄŸini izlediÄŸi listedir. Kurallar `AGENTS.md` â†’ **"GÃ¶rev akÄ±ÅŸÄ±"** bÃ¶lÃ¼mÃ¼ndedir; gÃ¶rev almadan Ã¶nce onu oku.

Faz planÄ± `docs/PLAN.md` dosyasÄ±ndadÄ±r; burada tÃ¼m fazlarÄ±n (0â€“6) gÃ¶revleri vardÄ±r. **YalnÄ±zca `AGENTS.md`'de aktif olan fazÄ±n gÃ¶revi alÄ±nÄ±r.** Her faz, Ã¶ncekinin kapanÄ±ÅŸ gÃ¶revi `[x]` olmadan baÅŸlamaz (T0.8, T1.29, T2.20, T3.19, T4.12, T5.9). OpenCode incelemesi `docs/REFERENCE_NOTES.md`'dedir; Ã¶neriler ve aÃ§Ä±k sorular dosyanÄ±n sonundadÄ±r.

## Durum iÅŸaretleri

| Ä°ÅŸaret | AnlamÄ± | SatÄ±r sonuna yazÄ±lacak |
|---|---|---|
| `[ ]` | BoÅŸta | â€” |
| `[~]` | Ãœzerinde Ã§alÄ±ÅŸÄ±lÄ±yor | `â€” Ajan: <ajan-adÄ±> Â· <tarih>` |
| `[x]` | Bitti | `â€” Ajan: <ajan-adÄ±> Â· <tarih> Â· <commit hash>` |
| `[!]` | Onay bekliyor (yalnÄ±zca Orta) | `â€” Ajan: <ajan-adÄ±> Â· <tarih> Â· <commit hash>` |

- Ajan adÄ± biÃ§imi: `<araÃ§>/<model>` (Ã¶rn. `claude-code/opus-5.5`, `opencode/glm-5.3`, `codex/deepseek-v4.1-flash`). Ortamda `AGENT_NAME` deÄŸiÅŸkeni tanÄ±mlÄ±ysa o kullanÄ±lÄ±r.
- Tarih biÃ§imi: `YYYY-MM-DD`.
- Bir baÄŸÄ±mlÄ±lÄ±k yalnÄ±zca `[x]` ise tamamlanmÄ±ÅŸ sayÄ±lÄ±r; `[!]` yetmez.

## Zorluk seviyeleri

- **Kolay:** tek dosya, baÄŸÄ±msÄ±z, kÄ±sa sÃ¼rer. (ModÃ¼lÃ¼ baÄŸlamak iÃ§in `lib.rs`'ye `mod` satÄ±rÄ± eklemek serbesttir.)
- **Normal:** tek crate veya tek konu, birkaÃ§ dosya, test gerektirir.
- **Orta:** birden fazla modÃ¼lÃ¼ etkiler veya gÃ¼venlik aÃ§Ä±sÄ±ndan kritiktir. Bitince `[!]` olur ve **insan onayÄ±** gerekir.
- FazÄ±n sonradan eklenen gÃ¶revlerinde kimlik sÄ±rasÄ± dosya sÄ±rasÄ±ndan farklÄ± olabilir; seÃ§imde dosya sÄ±rasÄ± geÃ§erlidir.

## TÃ¼m gÃ¶revler iÃ§in ortak "bitti" koÅŸullarÄ±

Her gÃ¶revin kendi kriterine ek olarak:

- `cargo fmt`, `cargo clippy -- -D warnings` ve `cargo test` temiz.
- Yeni baÄŸÄ±mlÄ±lÄ±k eklendiyse `cargo audit` Ã§alÄ±ÅŸtÄ±rÄ±lmÄ±ÅŸ (kurulu deÄŸilse: `cargo install cargo-audit`) ve lisansÄ±n MIT/Apache-2.0 uyumlu olduÄŸu doÄŸrulanmÄ±ÅŸ.
- AÄŸ kodu testleri `wiremock` kullanÄ±r; gerÃ§ek API'ye istek atÄ±lmaz.
- Bir crate'e ilk dokunan gÃ¶rev, ÅŸablondan kalan `add` fonksiyonunu ve testini kaldÄ±rÄ±r.

---

## Faz 0 â€” HazÄ±rlÄ±k

Bu liste oluÅŸturulmadan Ã¶nce tamamlananlar (gÃ¶rev aÃ§Ä±lmadÄ±): GitHub reposu, Cargo workspace ve boÅŸ crate'ler, `AGENTS.md`, `CLAUDE.md`, `docs/PLAN.md`. `PLAN.md` kutucuklarÄ± T0.8'de iÅŸaretlenir.

### Kolay

- [x] **T0.1** â€” `.gitignore`'a `target/` ekle ve commit edilmiÅŸ `target/` klasÃ¶rÃ¼nÃ¼ git takibinden Ã§Ä±kar â€” Ajan: opencode/deepseek-v4.1-flash Â· 2026-12-06 Â· f7028ffebda454bf3c32e53ddc997f2cbec16f9a
  - Yer: `.gitignore` (git index: `target/`)
  - BaÄŸÄ±mlÄ±: â€”
  - Bitti sayÄ±lÄ±r: `git ls-files target` boÅŸ; `cargo test` sonrasÄ±nda `git status` iÃ§inde `target/` gÃ¶rÃ¼nmÃ¼yor. Git geÃ§miÅŸi yeniden yazÄ±lmamÄ±ÅŸ, `reference/` deÄŸiÅŸtirilmemiÅŸ.

- [x] **T0.2** â€” MIT `LICENSE` dosyasÄ± ekle â€” Ajan: claude-code/haiku-5.5 Â· 2026-12-06 Â· 26f64bb797c817c4f03fb09ff00f43ab3ec7690f
  - Yer: `LICENSE`
  - BaÄŸÄ±mlÄ±: T0.1
  - Bitti sayÄ±lÄ±r: Standart MIT metni mevcut; telif sahibi adÄ± kullanÄ±cÄ±ya sorularak yazÄ±lmÄ±ÅŸ.

- [x] **T0.3** â€” `README.md` yaz: amaÃ§, "Bu proje resmi deÄŸildir" uyarÄ±sÄ±, EVREN ile iliÅŸki â€” Ajan: claude-code/haiku-5.5 Â· 2026-12-06 Â· 95bf02f4c58c4cf5853d9a04b0c8e0865a33a95e
  - Yer: `README.md`
  - BaÄŸÄ±mlÄ±: T0.1
  - Bitti sayÄ±lÄ±r: TÃ¼rkÃ§e ve sade metin; uyarÄ± dosyanÄ±n en Ã¼stÃ¼nde gÃ¶rÃ¼nÃ¼r; resmiyet izlenimi veren ifade veya logo yok.

- [~] **T0.4** â€” `SECURITY.md` yaz: gÃ¼venlik aÃ§Ä±ÄŸÄ± bildirme yolu â€” Ajan: claude-code/haiku-5.5 Â· 2026-12-06
  - Yer: `SECURITY.md`
  - BaÄŸÄ±mlÄ±: T0.1
  - Bitti sayÄ±lÄ±r: Bildirim kanalÄ± kullanÄ±cÄ±ya onaylatÄ±lmÄ±ÅŸ (Ã¶neri: GitHub private vulnerability reporting); kiÅŸisel e-posta izinsiz yazÄ±lmamÄ±ÅŸ; aÃ§Ä±ÄŸÄ±n herkese aÃ§Ä±k issue ile bildirilmemesi isteniyor.

- [x] **T0.5** â€” `NOTICE` dosyasÄ±nda OpenCode telif notunu koru â€” Ajan: claude-code/haiku-5.5 Â· 2026-12-06 Â· c6e900626808066c4954c92f42fe7b220df1440c
  - Yer: `NOTICE`
  - BaÄŸÄ±mlÄ±: T0.6
  - Bitti sayÄ±lÄ±r: Telif satÄ±rÄ± ve MIT izin metni `reference/opencode/LICENSE` dosyasÄ±ndan aynen alÄ±nmÄ±ÅŸ; projenin OpenCode'u yalnÄ±zca referans aldÄ±ÄŸÄ± belirtilmiÅŸ.

- [x] **T0.11** â€” `README.md` lisans satÄ±rÄ±nÄ± mevcut kÃ¶k `LICENSE` dosyasÄ±na baÄŸla ("hazÄ±rlÄ±k aÅŸamasÄ±ndadÄ±r" ifadesini kaldÄ±r) â€” Ajan: claude-code/haiku-5.5 Â· 2026-12-06 Â· 898d8194881a15fa0349f12cde9b7ef11b274a33
  - Yer: `README.md`
  - BaÄŸÄ±mlÄ±: T0.2, T0.3
  - Bitti sayÄ±lÄ±r: "Lisans dosyasÄ± hazÄ±rlÄ±k aÅŸamasÄ±ndadÄ±r" cÃ¼mlesi kalkmÄ±ÅŸ; README kÃ¶k `LICENSE` (MIT) dosyasÄ±na doÄŸru baÄŸlanÄ±yor; etkin lisansÄ±n depodaki dosya olduÄŸu yazÄ±yor, uygulamanÄ±n yayÄ±mlandÄ±ÄŸÄ± iddia edilmiyor; diÄŸer README iÃ§eriÄŸi aynen korunmuÅŸ.

### Normal

- [x] **T0.6** â€” OpenCode'u `reference/opencode` altÄ±na git submodule olarak ekle â€” Ajan: emre (manuel) Â· 2026-12-03 Â· opencode@20828e9
  - Yer: `.gitmodules`, `.gitignore`, `reference/opencode`, `.git/modules/reference/opencode`
  - BaÄŸÄ±mlÄ±: T0.1
  - Not: KullanÄ±cÄ± kararÄ±yla elle kapatÄ±ldÄ±. KlasÃ¶r dolu (`anomalyco/opencode`), ancak submodule kaydÄ± (`.gitmodules`) henÃ¼z yok; aÅŸaÄŸÄ±daki Ã¶lÃ§Ã¼tÃ¼n bu kÄ±smÄ± T0.10'da izleniyor.
  - Bitti sayÄ±lÄ±r: `git submodule status` tek bir commit'e sabitlenmiÅŸ submodule gÃ¶steriyor; temiz bir klonda `git submodule update --init` Ã§alÄ±ÅŸÄ±yor; submodule iÃ§eriÄŸi deÄŸiÅŸtirilmemiÅŸ; `.gitignore`'daki `/reference/opencode/` satÄ±rÄ± kaldÄ±rÄ±lmÄ±ÅŸ.

- [x] **T0.7** â€” GitHub Actions CI: `fmt`, `clippy`, `test`, `cargo audit` (Windows + Linux) â€” Ajan: opencode/deepseek-v4.1-flash Â· 2026-12-06 Â· 49e50038d26544b19efba74c18df588ee1c24830
  - Yer: `.github/workflows/ci.yml`
  - BaÄŸÄ±mlÄ±: T0.1
  - Bitti sayÄ±lÄ±r: BoÅŸ workspace iki iÅŸletim sisteminde de CI'da yeÅŸil; `main` ve `task/**` dallarÄ±nda Ã§alÄ±ÅŸÄ±yor; iÅŸ akÄ±ÅŸÄ± izinleri salt okunur; submodule indirilmiyor; gizli anahtar kullanÄ±lmÄ±yor.

- [x] **T0.9** â€” `reference/opencode` inceleme notlarÄ± ve tÃ¼m fazlarÄ±n gÃ¶rev gÃ¶zden geÃ§irmesi â€” Ajan: claude-code/sonnet-5.5 Â· 2026-12-03 Â· ac0af86
  - Yer: `docs/REFERENCE_NOTES.md`, `docs/TASKS.md`, `docs/notes/T0.9.md`, `AGENTS.md`
  - BaÄŸÄ±mlÄ±: T0.6
  - Bitti sayÄ±lÄ±r: Ajan dÃ¶ngÃ¼sÃ¼, araÃ§ sistemi, izinler, MCP, skill yÃ¼kleyici, oturum saklama, saÄŸlayÄ±cÄ± katmanÄ± ve arayÃ¼z dosya yollarÄ±yla anlatÄ±lmÄ±ÅŸ; her biri crate ve fazla eÅŸlenmiÅŸ; GÃ¼venli Modda taÅŸÄ±nmayacaklar listelenmiÅŸ; Faz 0â€“6 gÃ¶revleri ve Ã¶neriler `TASKS.md`'de; `reference/` deÄŸiÅŸtirilmemiÅŸ.

- [x] **T0.10** â€” `reference/opencode` klasÃ¶rÃ¼nÃ¼ git submodule olarak kaydet â€” Ajan: claude-code/sonnet-5.5 Â· 2026-12-06 Â· f4ee0645bfa3feb866f6227f419a7575c983f765
  - Yer: `.gitmodules`, `.gitignore`, git index
  - BaÄŸÄ±mlÄ±: T0.1, T0.6
  - Not: Ã–1 yanÄ±tlandÄ± (submodule). KullanÄ±cÄ± isteÄŸiyle T0.1'den Ã¶nce yapÄ±ldÄ±.
  - Bitti sayÄ±lÄ±r: `git submodule status` `20828e9` (veya kullanÄ±cÄ±nÄ±n seÃ§tiÄŸi) commit'i gÃ¶steriyor; temiz klonda `git submodule update --init` Ã§alÄ±ÅŸÄ±yor; `.gitignore`'daki `/reference/opencode/` satÄ±rÄ± kaldÄ±rÄ±lmÄ±ÅŸ; `reference/` iÃ§indeki dosyalar deÄŸiÅŸmemiÅŸ.

### Orta

- [x] **T0.8** â€” Faz 0 kapanÄ±ÅŸÄ±: doÄŸrula, `PLAN.md` ve `AGENTS.md` faz tablosunu gÃ¼ncelle, Faz 1'i aktif yap â€” Ajan: opencode/deepseek-v4.1-flash Â· 2026-12-06 Â· cd3ac2c9e488dcb1e1b78b9c890fa455871cbcb7
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - BaÄŸÄ±mlÄ±: T0.1, T0.2, T0.3, T0.5, T0.6, T0.7, T0.9, T0.10
  - Not: T0.4 (`SECURITY.md`) Ã¶nkoÅŸulu 2026-12-06 kullanÄ±cÄ± kararÄ±yla aÃ§Ä±k devredildi; `SECURITY.md` kutusu aÃ§Ä±kken kalan Faz 0 Ã¶lÃ§Ã¼tleri doÄŸrulanacak.
  - Bitti sayÄ±lÄ±r: `main` Ã¼zerinde CI yeÅŸil; Faz 0 kutucuklarÄ± iÅŸaretli; faz tablosunda Faz 0 bitti, Faz 1 "â³ Aktif"; insan onayÄ± verilmiÅŸ.

---

## Faz 1 â€” Rust Ã§ekirdek (arayÃ¼zsÃ¼z)

### Kolay

- [~] **T1.1** â€” Ä°Ã§erikteki `<think>` / `</think>` etiketlerini kaÃ§Ä±ÅŸlayan fonksiyon — Ajan: codex/gpt-6-luna · 2026-12-06
  - Yer: `crates/evren-client/src/escape.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: AÃ§Ä±lÄ±ÅŸ ve kapanÄ±ÅŸ etiketleri `AGENTS.md` Â§6'ya uygun kaÃ§Ä±ÅŸlanÄ±yor; etiketsiz metin deÄŸiÅŸmiyor; birim testleri var.

- [ ] **T1.2** â€” `x-evren-daily-remaining-tokens` baÅŸlÄ±ÄŸÄ±ndan kalan kotayÄ± okuma
  - Yer: `crates/evren-client/src/quota.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: GeÃ§erli, eksik ve bozuk baÅŸlÄ±k deÄŸerleri testli; hiÃ§birinde panik yok.

- [ ] **T1.3** â€” Model veri tipleri ve `capabilities.tools == true` filtresi
  - Yer: `crates/evren-client/src/models.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: Ã–rnek JSON ayrÄ±ÅŸtÄ±rÄ±lÄ±yor; bilinmeyen alanlar hata vermiyor; `capabilities` eksikse model araÃ§ desteksiz sayÄ±lÄ±yor; testli.

- [ ] **T1.4** â€” Hata tÃ¼rleri iÃ§in sade, suÃ§lamayan TÃ¼rkÃ§e kullanÄ±cÄ± mesajlarÄ±
  - Yer: `crates/evren-client/src/messages.rs`
  - BaÄŸÄ±mlÄ±: T1.6
  - Bitti sayÄ±lÄ±r: Her hata tÃ¼rÃ¼nÃ¼n mesajÄ± var; baÄŸlantÄ± hatasÄ± metni `AGENTS.md` Â§6 ile birebir aynÄ±; `402` Kredi Merkezi'ne yÃ¶nlendiriyor; mesajlarda anahtar veya ham yanÄ±t yok; testli.

- [ ] **T1.5** â€” Sabit sistem istemi
  - Yer: `crates/core/src/prompt.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: Ä°stem her Ã§aÄŸrÄ±da bayt bayt aynÄ± (tarih, kullanÄ±cÄ± adÄ± gibi deÄŸiÅŸken iÃ§ermiyor); projeyi resmi gibi tanÄ±tmÄ±yor; testli.

- [ ] **T1.31** â€” Uzun araÃ§ Ã§Ä±ktÄ±sÄ±nÄ± sÄ±nÄ±rlama (satÄ±r ve bayt Ã¼st sÄ±nÄ±rÄ±)
  - Yer: `crates/core/src/output.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: SÄ±nÄ±r aÅŸÄ±lÄ±nca Ã§Ä±ktÄ± kÄ±rpÄ±lÄ±yor ve kÄ±rpÄ±ldÄ±ÄŸÄ± belirtiliyor; UTF-8 karakteri bÃ¶lÃ¼nmÃ¼yor; tam Ã§Ä±ktÄ± diske yazÄ±lmÄ±yor; testli.

### Normal

- [ ] **T1.6** â€” Hata tipleri: karar `error.code` Ã¼zerinden, `Retry-After` ayrÄ±ÅŸtÄ±rma
  - Yer: `crates/evren-client/src/error.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: `AGENTS.md` Â§6'daki tÃ¼m kodlar ve bilinmeyen kod durumu testli; mesaj metnine gÃ¶re karar veren kod yok; `thiserror` kullanÄ±lÄ±yor.

- [ ] **T1.7** â€” API anahtarÄ± tipi: Ã¶nek doÄŸrulama ve gizlenmiÅŸ `Debug`
  - Yer: `crates/evren-client/src/auth.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: `evren_llm_` kabul, `evren_plt_` ve diÄŸerleri anlaÅŸÄ±lÄ±r hatayla ret; `Debug` Ã§Ä±ktÄ±sÄ± ve hata mesajlarÄ± anahtarÄ± iÃ§ermiyor; testli.

- [ ] **T1.8** â€” Ä°stemci temeli ve `/v1/models`, `/v1/models/{id}`, `/v1/quota`
  - Yer: `crates/evren-client/src/`
  - BaÄŸÄ±mlÄ±: T1.2, T1.3, T1.6, T1.7, T1.15
  - Bitti sayÄ±lÄ±r: TÃ¼m istekler `policy` istemcisinden geÃ§iyor; yalnÄ±zca tek kimlik baÅŸlÄ±ÄŸÄ± gÃ¶nderiliyor; Ã¼Ã§ uÃ§ nokta `wiremock` ile testli.

- [ ] **T1.9** â€” AkÄ±ÅŸtaki araÃ§ Ã§aÄŸrÄ±sÄ± (tool call) parÃ§alarÄ±nÄ± birleÅŸtirme
  - Yer: `crates/evren-client/src/tool_calls.rs`
  - BaÄŸÄ±mlÄ±: T1.20
  - Bitti sayÄ±lÄ±r: ParÃ§alÄ± argÃ¼manlar, birden fazla Ã§aÄŸrÄ± ve bozuk JSON testli; eksik Ã§aÄŸrÄ± Ã§alÄ±ÅŸtÄ±rÄ±labilir olarak dÃ¶nmÃ¼yor.

- [ ] **T1.10** â€” Mesaj tipleri, `Tool` arayÃ¼zÃ¼ ve araÃ§ kayÄ±t defteri
  - Yer: `crates/core/src/`
  - BaÄŸÄ±mlÄ±: T1.17
  - Bitti sayÄ±lÄ±r: Her araÃ§ onay seviyesi belirtmeden kaydedilemiyor; araÃ§ tanÄ±mlarÄ± her seferinde aynÄ± sÄ±rada ve aynÄ± baytlarla serileÅŸtiriliyor; testli.

- [ ] **T1.11** â€” Okuma araÃ§larÄ±: dosya listele, dosya oku
  - Yer: `crates/core/src/tools/`
  - BaÄŸÄ±mlÄ±: T1.10, T1.18, T1.23, T1.31, T1.33
  - Bitti sayÄ±lÄ±r: Onay seviyesi "okuma"; klasÃ¶r dÄ±ÅŸÄ±na eriÅŸim reddediliyor; bÃ¼yÃ¼k ve ikili dosyalar anlaÅŸÄ±lÄ±r TÃ¼rkÃ§e hatayla ele alÄ±nÄ±yor; her iÅŸlem denetim kaydÄ±na yazÄ±lÄ±yor; testli.

- [ ] **T1.12** â€” Dosya anlÄ±k gÃ¶rÃ¼ntÃ¼sÃ¼ ve deÄŸiÅŸiklikleri geri alma
  - Yer: `crates/core/src/snapshot.rs`
  - BaÄŸÄ±mlÄ±: T1.23
  - Bitti sayÄ±lÄ±r: DeÄŸiÅŸtirme ve yeni dosya oluÅŸturma geri alÄ±nabiliyor; anlÄ±k gÃ¶rÃ¼ntÃ¼ alÄ±namazsa yazma engelleniyor; testli.

- [ ] **T1.13** â€” CLI iskeleti: `evren-ajan` ikilisi, `login` ve `chat` alt komutlarÄ± (boÅŸ)
  - Yer: `crates/cli/` (yeni crate; `AGENTS.md` Â§3 klasÃ¶r yapÄ±sÄ±na eklenir)
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: `--help` TÃ¼rkÃ§e; `anyhow` ve `tracing` kurulu; log Ã§Ä±ktÄ±sÄ± yalnÄ±zca yerelde; alt komutlar "henÃ¼z hazÄ±r deÄŸil" diyor; testli.

- [ ] **T1.33** â€” Metin kodlamasÄ± ve satÄ±r sonlarÄ±nÄ± koruma (UTF-8, BOM, CRLF, Windows-1254)
  - Yer: `crates/core/src/text.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: Okunup yazÄ±lan dosyanÄ±n kodlamasÄ± ve satÄ±r sonu deÄŸiÅŸmiyor; TÃ¼rkÃ§e karakterler testli; tanÄ±nmayan kodlamada dosya bozulmadan TÃ¼rkÃ§e hata veriliyor.

- [ ] **T1.34** â€” TÃ¼rkÃ§e araÃ§ Ã§aÄŸrÄ±sÄ± test seti ve Ã¶lÃ§Ã¼m aracÄ±
  - Yer: `crates/cli/src/eval/`, `docs/`
  - BaÄŸÄ±mlÄ±: T1.9, T1.20, T1.22
  - Bitti sayÄ±lÄ±r: Senaryolar sahte veri iÃ§eriyor; otomatik testler `wiremock` kullanÄ±yor; gerÃ§ek Ã¶lÃ§Ã¼mÃ¼ yalnÄ±zca kullanÄ±cÄ± kendi anahtarÄ±yla elle baÅŸlatÄ±yor; model bazÄ±nda sonuÃ§ raporu Ã¼retiliyor.

### Orta

- [ ] **T1.14** â€” `policy.toml` okuyucu: `secure` (varsayÄ±lan) / `open` modu, yÃ¶netici kilidi
  - Yer: `crates/policy/src/config.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: Windows ve Linux yÃ¶netici yollarÄ± `cfg` ile ayrÄ±lmÄ±ÅŸ; yÃ¶netici kilidi her zaman kazanÄ±yor; dosya yoksa mod `secure`; bozuk yÃ¶netici dosyasÄ± gÃ¼venli tarafta kalÄ±yor; testli.

- [ ] **T1.15** â€” Host allowlist'li tek HTTP istemcisi
  - Yer: `crates/policy/src/http.rs`
  - BaÄŸÄ±mlÄ±: T1.14
  - Bitti sayÄ±lÄ±r: Liste dÄ±ÅŸÄ± istek aÄŸa Ã§Ä±kmadan reddediliyor; yÃ¶nlendirmeler de denetleniyor; gÃ¼venli modda yalnÄ±zca EVREN'e HTTPS; `reqwest` rustls; alt alan adÄ± ve URL hileleri testli.

- [ ] **T1.16** â€” Kurumsal proxy ve Ã¶zel CA sertifikasÄ± desteÄŸi
  - Yer: `crates/policy/src/http.rs`, `crates/policy/src/config.rs`
  - BaÄŸÄ±mlÄ±: T1.15
  - Bitti sayÄ±lÄ±r: Proxy ve CA ayardan okunuyor; sertifika doÄŸrulamasÄ±nÄ± kapatan seÃ§enek yok; proxy parolasÄ± loglanmÄ±yor; allowlist proxy ile de geÃ§erli; testli.

- [ ] **T1.17** â€” Onay seviyeleri ve onaylayÄ±cÄ± arayÃ¼zÃ¼
  - Yer: `crates/policy/src/approval.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: Okuma otomatik; yazma, silme ve komut kullanÄ±cÄ± onayÄ± istiyor; yanÄ±t yoksa veya hata olursa sonuÃ§ "ret"; testli.

- [ ] **T1.18** â€” Denetim kaydÄ± (zaman, araÃ§, hedef; iÃ§erik yok)
  - Yer: `crates/policy/src/audit.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: KayÄ±t yalnÄ±zca yerel ve ekleme biÃ§iminde; kayÄ±t tipinde iÃ§erik alanÄ± yok; hedefteki satÄ±r sonu karakterleri sahte kayÄ±t Ã¼retemiyor; testli.

- [ ] **T1.19** â€” KullanÄ±m ÅŸartlarÄ± akÄ±ÅŸÄ±: status â†’ text â†’ kullanÄ±cÄ± onayÄ± â†’ accept
  - Yer: `crates/evren-client/src/terms.rs`
  - BaÄŸÄ±mlÄ±: T1.8
  - Bitti sayÄ±lÄ±r: AÃ§Ä±k kullanÄ±cÄ± onayÄ± olmadan `accept` Ã§aÄŸrÄ±lamÄ±yor; onaylanan sÃ¼rÃ¼m numarasÄ± gÃ¶nderiliyor; ret ve sÃ¼rÃ¼m deÄŸiÅŸikliÄŸi `wiremock` ile testli.

- [ ] **T1.20** â€” `/v1/chat/completions` SSE istemcisi
  - Yer: `crates/evren-client/src/chat.rs`, `crates/evren-client/src/sse.rs`
  - BaÄŸÄ±mlÄ±: T1.1, T1.8
  - Bitti sayÄ±lÄ±r: `reasoning` ve `reasoning_content` okunuyor; `:` satÄ±rlarÄ± atlanÄ±yor; okuma zaman aÅŸÄ±mÄ± en az 120 sn; dÃ¼ÅŸÃ¼nen modellerde `max_tokens` en az 2048; bÃ¶lÃ¼nmÃ¼ÅŸ parÃ§alar, kopan akÄ±ÅŸ ve `<think>` kaÃ§Ä±ÅŸÄ± testli.

- [ ] **T1.21** â€” Tekrar deneme kurallarÄ± ve `GET /v1/requests/{id}` durum sorgusu
  - Yer: `crates/evren-client/src/retry.rs`
  - BaÄŸÄ±mlÄ±: T1.8, T1.20
  - Bitti sayÄ±lÄ±r: `429` `Retry-After` kadar bekliyor; `model_capacity_exhausted` / `service_busy` sÄ±nÄ±rlÄ± sayÄ±da deneniyor; `execution_unknown` asla otomatik tekrar edilmiyor; testli.

- [ ] **T1.22** â€” `keyring` ile API anahtarÄ± saklama
  - Yer: `crates/evren-client/src/keystore.rs`
  - BaÄŸÄ±mlÄ±: T1.7
  - Bitti sayÄ±lÄ±r: Kaydet, oku, sil Ã§alÄ±ÅŸÄ±yor; anahtar zinciri yoksa dÃ¼z dosyaya dÃ¼ÅŸÃ¼lmÃ¼yor, TÃ¼rkÃ§e hata veriliyor; testler gerÃ§ek anahtar zincirine yazmÄ±yor.

- [ ] **T1.23** â€” Ã‡alÄ±ÅŸma klasÃ¶rÃ¼ sÄ±nÄ±rÄ± (gÃ¼venli yol Ã§Ã¶zÃ¼mleme)
  - Yer: `crates/core/src/paths.rs`
  - BaÄŸÄ±mlÄ±: T0.8
  - Bitti sayÄ±lÄ±r: `..`, mutlak yol, sembolik baÄŸlantÄ± / junction ve Windows Ã¶zel yollarÄ± (UNC, aygÄ±t adlarÄ±) ile klasÃ¶r dÄ±ÅŸÄ±na Ã§Ä±kÄ±lamÄ±yor; Windows ve Linux iÃ§in testli.

- [ ] **T1.24** â€” Yazma araÃ§larÄ±: dosya yaz, dosya dÃ¼zenle
  - Yer: `crates/core/src/tools/`
  - BaÄŸÄ±mlÄ±: T1.11, T1.12, T1.17, T1.18
  - Bitti sayÄ±lÄ±r: OnaysÄ±z yazma mÃ¼mkÃ¼n deÄŸil; yazmadan Ã¶nce anlÄ±k gÃ¶rÃ¼ntÃ¼ alÄ±nÄ±yor; klasÃ¶r dÄ±ÅŸÄ± reddediliyor; denetim kaydÄ±nda iÃ§erik yok; testli.

- [ ] **T1.25** â€” Ajan dÃ¶ngÃ¼sÃ¼: mesaj â†’ model â†’ araÃ§ Ã§aÄŸrÄ±sÄ± â†’ onay â†’ Ã§alÄ±ÅŸtÄ±rma â†’ sonuÃ§ â†’ model
  - Yer: `crates/core/src/agent.rs`
  - BaÄŸÄ±mlÄ±: T1.5, T1.9, T1.10, T1.17, T1.18, T1.21
  - Bitti sayÄ±lÄ±r: Sahte model ile uÃ§tan uca test; reddedilen araÃ§ Ã§alÄ±ÅŸmÄ±yor ve modele bildiriliyor; tur sÄ±nÄ±rÄ± var; sistem istemi ve araÃ§ tanÄ±mlarÄ± turlar arasÄ±nda aynÄ±.

- [ ] **T1.26** â€” Oturum geÃ§miÅŸi: yerel ve ÅŸifreli
  - Yer: `crates/core/src/history.rs`
  - BaÄŸÄ±mlÄ±: T1.10, T1.22
  - Bitti sayÄ±lÄ±r: Diskte dÃ¼z metin yok (testle doÄŸrulanmÄ±ÅŸ); ÅŸifre anahtarÄ± anahtar zincirinde; kurcalanmÄ±ÅŸ dosya reddediliyor; kullanÄ±lan ÅŸifreleme kÃ¼tÃ¼phanesi gerekÃ§esiyle belirtilmiÅŸ.

- [ ] **T1.27** â€” CLI `login`: anahtar giriÅŸi, ÅŸartlarÄ±n gÃ¶sterilmesi ve onayÄ±
  - Yer: `crates/cli/src/`
  - BaÄŸÄ±mlÄ±: T1.4, T1.13, T1.19, T1.22
  - Bitti sayÄ±lÄ±r: Anahtar ekranda gÃ¶rÃ¼nmÃ¼yor; yanlÄ±ÅŸ anahtar tÃ¼rÃ¼nde TÃ¼rkÃ§e uyarÄ±; ÅŸartlar yalnÄ±zca kullanÄ±cÄ± aÃ§Ä±kÃ§a onaylarsa kabul ediliyor; `wiremock` ile testli.

- [ ] **T1.28** â€” CLI `chat`: akÄ±ÅŸlÄ± sohbet, onay sorularÄ±, geri alma
  - Yer: `crates/cli/src/`
  - BaÄŸÄ±mlÄ±: T1.24, T1.25, T1.26, T1.27, T1.32
  - Bitti sayÄ±lÄ±r: SeÃ§ilen klasÃ¶rde dosya okunup onayla dÃ¼zenlenebiliyor ve geri alÄ±nabiliyor; yalnÄ±zca araÃ§ destekli modeller kullanÄ±lÄ±yor; kalan kota gÃ¶steriliyor; `wiremock` ile testli.

- [ ] **T1.30** â€” BaÄŸlam sÄ±nÄ±rÄ± yÃ¶netimi: uzun sohbette eski araÃ§ Ã§Ä±ktÄ±larÄ±nÄ± kÄ±saltma / Ã¶zetleme
  - Yer: `crates/core/src/context.rs`
  - BaÄŸÄ±mlÄ±: T1.25
  - Bitti sayÄ±lÄ±r: Model sÄ±nÄ±rÄ± aÅŸÄ±lmadan Ã¶nce devreye giriyor; sistem istemi ve araÃ§ tanÄ±mlarÄ± deÄŸiÅŸmiyor; sÄ±ÄŸmÄ±yorsa TÃ¼rkÃ§e hata; sahte model ile testli.

- [ ] **T1.32** â€” Durdurma (iptal) ve yarÄ±m kalan araÃ§ Ã§aÄŸrÄ±larÄ±nÄ± gÃ¼venli kapatma
  - Yer: `crates/core/src/`
  - BaÄŸÄ±mlÄ±: T1.25, T1.26
  - Bitti sayÄ±lÄ±r: KullanÄ±cÄ± durdurunca akÄ±ÅŸ ve araÃ§lar kesiliyor; yeniden aÃ§Ä±lÄ±ÅŸta yarÄ±m Ã§aÄŸrÄ±lar "kesildi" iÅŸaretleniyor ve asla otomatik tekrar Ã§alÄ±ÅŸtÄ±rÄ±lmÄ±yor; testli.

- [ ] **T1.29** â€” Faz 1 kapanÄ±ÅŸÄ±: uÃ§tan uca doÄŸrulama ve belge gÃ¼ncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - BaÄŸÄ±mlÄ±: T1.1, T1.2, T1.3, T1.4, T1.5, T1.6, T1.7, T1.8, T1.9, T1.10, T1.11, T1.12, T1.13, T1.14, T1.15, T1.16, T1.17, T1.18, T1.19, T1.20, T1.21, T1.22, T1.23, T1.24, T1.25, T1.26, T1.27, T1.28, T1.30, T1.31, T1.32, T1.33, T1.34
  - Bitti sayÄ±lÄ±r: `PLAN.md`'deki Faz 1 "bitti sayÄ±lÄ±r" maddeleri tek tek gÃ¶sterilmiÅŸ (gerÃ§ek EVREN denemesini kullanÄ±cÄ± kendi anahtarÄ±yla yapar); CI yeÅŸil; faz gÃ¼venlik gÃ¶zden geÃ§irmesi yapÄ±lmÄ±ÅŸ; faz tablosu gÃ¼ncel; Faz 2 gÃ¶revleri gÃ¶zden geÃ§irilmiÅŸ; insan onayÄ± verilmiÅŸ.

---

## Faz 2 â€” Ofis araÃ§larÄ±

### Kolay

- [ ] **T2.1** â€” TC kimlik no bulucu (saÄŸlama algoritmasÄ±yla)
  - Yer: `crates/masking/src/tckn.rs`
  - BaÄŸÄ±mlÄ±: T1.29
  - Bitti sayÄ±lÄ±r: GeÃ§erli numaralar bulunuyor, saÄŸlamasÄ± tutmayanlar atlanÄ±yor; yalnÄ±zca Ã¼retilmiÅŸ sahte veriyle testli.

- [ ] **T2.2** â€” IBAN bulucu (mod-97)
  - Yer: `crates/masking/src/iban.rs`
  - BaÄŸÄ±mlÄ±: T1.29
  - Bitti sayÄ±lÄ±r: BoÅŸluklu ve bitiÅŸik yazÄ±m testli; mod-97 tutmayan dizi eÅŸleÅŸmiyor.

- [ ] **T2.3** â€” Telefon numarasÄ± bulucu
  - Yer: `crates/masking/src/phone.rs`
  - BaÄŸÄ±mlÄ±: T1.29
  - Bitti sayÄ±lÄ±r: YaygÄ±n TÃ¼rkiye yazÄ±mlarÄ± testli; TC kimlik no ve tutarlar telefon sanÄ±lmÄ±yor.

- [ ] **T2.4** â€” E-posta bulucu
  - Yer: `crates/masking/src/email.rs`
  - BaÄŸÄ±mlÄ±: T1.29
  - Bitti sayÄ±lÄ±r: TÃ¼rkÃ§e metin iÃ§inde noktalama ile biten adresler testli.

### Normal

- [ ] **T2.5** â€” Sahte verili Ã¶rnek ofis dosyalarÄ± (xlsx, ods, docx, pdf)
  - Yer: `crates/mcp-office/tests/fixtures/`
  - BaÄŸÄ±mlÄ±: T1.29
  - Bitti sayÄ±lÄ±r: Dosyalarda gerÃ§ek kiÅŸisel veri yok; TÃ¼rkÃ§e karakter, formÃ¼l ve Ã§ok sayfa Ã¶rnekleri var; bir test hepsini buluyor.

- [ ] **T2.6** â€” Excel okuma (`calamine`)
  - Yer: `crates/mcp-office/src/excel/read.rs`
  - BaÄŸÄ±mlÄ±: T2.5, T2.18
  - Bitti sayÄ±lÄ±r: Sayfa listesi ve hÃ¼cre aralÄ±ÄŸÄ± okunuyor; bÃ¼yÃ¼k dosya sÄ±nÄ±rlÄ± Ã§Ä±ktÄ± veriyor; testli.

- [ ] **T2.7** â€” Excel yazma: hÃ¼cre ve yeni sÃ¼tun (`umya-spreadsheet`)
  - Yer: `crates/mcp-office/src/excel/write.rs`
  - BaÄŸÄ±mlÄ±: T2.6
  - Bitti sayÄ±lÄ±r: Onay seviyesi "yazma"; yazmadan Ã¶nce anlÄ±k gÃ¶rÃ¼ntÃ¼; dokunulmayan hÃ¼cre, biÃ§im ve sayfalar korunuyor; testli.

- [ ] **T2.8** â€” Excel formÃ¼l, biÃ§im ve sayfa iÅŸlemleri
  - Yer: `crates/mcp-office/src/excel/`
  - BaÄŸÄ±mlÄ±: T2.7
  - Bitti sayÄ±lÄ±r: FormÃ¼l yazma, temel biÃ§im, sayfa ekleme / adlandÄ±rma / silme onaylÄ± Ã§alÄ±ÅŸÄ±yor; testli.

- [ ] **T2.9** â€” `.ods` okuma ve yazma
  - Yer: `crates/mcp-office/src/ods.rs`
  - BaÄŸÄ±mlÄ±: T2.5, T2.18
  - Bitti sayÄ±lÄ±r: LibreOffice Ã¶rneÄŸi okunup yazÄ±lÄ±yor; kaybolabilecek Ã¶zellik varsa kullanÄ±cÄ± uyarÄ±lÄ±yor; testli.

- [ ] **T2.10** â€” Word okuma (`docx-rs`)
  - Yer: `crates/mcp-office/src/word/read.rs`
  - BaÄŸÄ±mlÄ±: T2.5, T2.18
  - Bitti sayÄ±lÄ±r: Paragraf, baÅŸlÄ±k ve tablo metni okunuyor; testli.

- [ ] **T2.11** â€” Word oluÅŸturma ve dÃ¼zenleme
  - Yer: `crates/mcp-office/src/word/write.rs`
  - BaÄŸÄ±mlÄ±: T2.10
  - Bitti sayÄ±lÄ±r: Onay ve anlÄ±k gÃ¶rÃ¼ntÃ¼ var; TÃ¼rkÃ§e karakter ve tablo testli; korunamayan iÃ§erik varsa Ã¶zgÃ¼n dosyanÄ±n Ã¼zerine yazÄ±lmÄ±yor.

- [ ] **T2.12** â€” PDF metin Ã§Ä±karma
  - Yer: `crates/mcp-office/src/pdf.rs`
  - BaÄŸÄ±mlÄ±: T2.5, T2.18
  - Bitti sayÄ±lÄ±r: Metinli PDF okunuyor; taranmÄ±ÅŸ PDF ayÄ±rt ediliyor; hiÃ§bir aÄŸ Ã§aÄŸrÄ±sÄ± yok; testli.

### Orta

- [ ] **T2.13** â€” Maskeleme motoru: maskele ve yanÄ±tta geri Ã§Ã¶z
  - Yer: `crates/masking/src/engine.rs`
  - BaÄŸÄ±mlÄ±: T2.1, T2.2, T2.3, T2.4
  - Bitti sayÄ±lÄ±r: AynÄ± deÄŸer aynÄ± yer tutucuyu alÄ±yor; akÄ±ÅŸta bÃ¶lÃ¼nmÃ¼ÅŸ yer tutucu Ã§Ã¶zÃ¼lÃ¼yor; eÅŸleme tablosu loglanmÄ±yor ve dÃ¼z metin saklanmÄ±yor; testli.

- [ ] **T2.14** â€” Maskelemenin yÃ¶netici politikasÄ±yla aÃ§Ä±lÄ±p kapatÄ±lmasÄ±
  - Yer: `crates/policy/src/config.rs`, `crates/masking`
  - BaÄŸÄ±mlÄ±: T2.13
  - Bitti sayÄ±lÄ±r: VarsayÄ±lan aÃ§Ä±k; yÃ¶netici kilidi kazanÄ±yor; bozuk ayarda aÃ§Ä±k kalÄ±yor; testli.

- [ ] **T2.15** â€” Modele giden tÃ¼m metinleri maskeleme katmanÄ±ndan geÃ§irme
  - Yer: `crates/core`, `crates/masking`
  - BaÄŸÄ±mlÄ±: T2.13, T2.14
  - Bitti sayÄ±lÄ±r: KullanÄ±cÄ± mesajÄ±, araÃ§ sonucu ve geÃ§miÅŸ maskeli gidiyor; araÃ§ argÃ¼manlarÄ± dosyaya yazÄ±lmadan Ã§Ã¶zÃ¼lÃ¼yor; giden istek gÃ¶vdesi `wiremock` ile denetleniyor.

- [ ] **T2.16** â€” `mcp-office` yerleÅŸik MCP sunucusu ve onay seviyeleri
  - Yer: `crates/mcp-office/src/server.rs`
  - BaÄŸÄ±mlÄ±: T2.8, T2.9, T2.11, T2.12
  - Bitti sayÄ±lÄ±r: Her aracÄ±n onay seviyesi var; aÄŸ portu aÃ§Ä±lmÄ±yor; araÃ§ tanÄ±mlarÄ± sabit sÄ±rada; testli.

- [ ] **T2.17** â€” Ã‡ekirdeÄŸin MCP istemcisi: yalnÄ±zca yerleÅŸik sunucu
  - Yer: `crates/core/src/mcp.rs`
  - BaÄŸÄ±mlÄ±: T2.15, T2.16
  - Bitti sayÄ±lÄ±r: DÄ±ÅŸ MCP sunucusu eklenemiyor; onay ve denetim kaydÄ± uygulanÄ±yor; sunucu hatasÄ± ajanÄ± Ã§Ã¶kertmiyor; testli.

- [ ] **T2.18** â€” GÃ¼venilmeyen dosyalara karÅŸÄ± sÄ±nÄ±rlar
  - Yer: `crates/mcp-office/src/limits.rs`
  - BaÄŸÄ±mlÄ±: T1.29
  - Bitti sayÄ±lÄ±r: Boyut ve aÃ§Ä±lmÄ±ÅŸ boyut sÄ±nÄ±rÄ± (zip bombasÄ±), XML dÄ±ÅŸ varlÄ±klarÄ± kapalÄ±, makrolar asla Ã§alÄ±ÅŸtÄ±rÄ±lmÄ±yor; kÃ¶tÃ¼ Ã¶rneklerle testli.

- [ ] **T2.19** â€” TaranmÄ±ÅŸ PDF iÃ§in EVREN `/v1/ocr`
  - Yer: `crates/evren-client/src/ocr.rs`, `crates/mcp-office/src/pdf.rs`
  - BaÄŸÄ±mlÄ±: T2.12, T2.15
  - Bitti sayÄ±lÄ±r: GÃ¶rÃ¼ntÃ¼ maskelenemediÄŸi iÃ§in her gÃ¶nderimde aÃ§Ä±k uyarÄ± ve onay; yalnÄ±zca base64 data URI; `policy` istemcisi; `wiremock` ile testli.

- [ ] **T2.20** â€” Faz 2 kapanÄ±ÅŸÄ±: doÄŸrulama, gÃ¼venlik gÃ¶zden geÃ§irmesi, belge gÃ¼ncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - BaÄŸÄ±mlÄ±: T2.1, T2.2, T2.3, T2.4, T2.5, T2.6, T2.7, T2.8, T2.9, T2.10, T2.11, T2.12, T2.13, T2.14, T2.15, T2.16, T2.17, T2.18, T2.19
  - Bitti sayÄ±lÄ±r: `PLAN.md` Faz 2 Ã¶rnek gÃ¶revi (ortalama hesapla, yeni sÃ¼tuna yaz) maskeli veriyle uÃ§tan uca gÃ¶sterilmiÅŸ. CI yeÅŸil; yeni aÄŸ Ã§aÄŸrÄ±sÄ±, araÃ§ ve baÄŸÄ±mlÄ±lÄ±klar gÃ¶zden geÃ§irilmiÅŸ; faz tablosu gÃ¼ncel; Faz 3 gÃ¶revleri gÃ¶zden geÃ§irilmiÅŸ; insan onayÄ± verilmiÅŸ.

---

## Faz 3 â€” MasaÃ¼stÃ¼ uygulama

### Kolay

- [ ] **T3.1** â€” ArayÃ¼zÃ¼n TÃ¼rkÃ§e metin dosyasÄ±
  - Yer: `app/src/i18n/tr`
  - BaÄŸÄ±mlÄ±: T3.12
  - Bitti sayÄ±lÄ±r: GÃ¶rÃ¼nen tÃ¼m metinler tek dosyadan geliyor; sade, suÃ§lamayan dil; resmiyet izlenimi yok.

- [ ] **T3.2** â€” GÃ¼venli Mod rozeti bileÅŸeni
  - Yer: `app/src/components/`
  - BaÄŸÄ±mlÄ±: T3.13
  - Bitti sayÄ±lÄ±r: Rozet gerÃ§ek Ã§ekirdek modunu gÃ¶steriyor; kapatÄ±lamÄ±yor; testli.

- [ ] **T3.3** â€” BaÄŸlantÄ± hatasÄ± ekranÄ±
  - Yer: `app/src/components/`
  - BaÄŸÄ±mlÄ±: T3.12
  - Bitti sayÄ±lÄ±r: Metin `AGENTS.md` Â§6 ile uyumlu; "tekrar dene" dÃ¼ÄŸmesi var; testli.

- [ ] **T3.4** â€” YanlÄ±ÅŸ anahtar tÃ¼rÃ¼ uyarÄ±sÄ± (`evren_plt_`)
  - Yer: `app/src/components/`
  - BaÄŸÄ±mlÄ±: T3.13
  - Bitti sayÄ±lÄ±r: DoÄŸrulama Ã§ekirdekteki anahtar tipinden geliyor; TÃ¼rkÃ§e uyarÄ±; anahtar loglanmÄ±yor.

- [ ] **T3.5** â€” "ResmileÅŸmesine destek ol" ekranÄ± (Forum, Oylama Merkezi, Sorun Panosu)
  - Yer: `app/src/screens/`
  - BaÄŸÄ±mlÄ±: T3.12
  - Bitti sayÄ±lÄ±r: Adresler kullanÄ±cÄ±dan alÄ±nmÄ±ÅŸ; yalnÄ±zca tÄ±klamayla tarayÄ±cÄ±da aÃ§Ä±lÄ±yor; projenin resmi olmadÄ±ÄŸÄ± yazÄ±yor.

- [ ] **T3.6** â€” KullanÄ±cÄ± kÄ±lavuzu
  - Yer: `docs/KILAVUZ.md`
  - BaÄŸÄ±mlÄ±: T3.16
  - Bitti sayÄ±lÄ±r: Teknik olmayan dil; kurulumdan ilk Excel iÅŸine kadar adÄ±m adÄ±m; kiÅŸisel veri uyarÄ±larÄ± var.

### Normal

- [ ] **T3.7** â€” Kurulum sihirbazÄ±: portalÄ± aÃ§ma, e-Devlet giriÅŸini anlatma, baÄŸlantÄ± testi
  - Yer: `app/src/wizard/`
  - BaÄŸÄ±mlÄ±: T3.13
  - Bitti sayÄ±lÄ±r: e-Devlet bilgisi veya Ã§erez istenmiyor; portal kullanÄ±cÄ±nÄ±n tarayÄ±cÄ±sÄ±nda aÃ§Ä±lÄ±yor; baÄŸlantÄ± testi TÃ¼rkÃ§e sonuÃ§ veriyor.

- [ ] **T3.8** â€” Sihirbaz gÃ¶rselleri ve "TakÄ±ldÄ±m" yardÄ±mÄ±
  - Yer: `app/src/wizard/`
  - BaÄŸÄ±mlÄ±: T3.7
  - Bitti sayÄ±lÄ±r: Her adÄ±mda gÃ¶rsel ve yardÄ±m var; gÃ¶rseller uygulama iÃ§inde, aÄŸdan yÃ¼klenmiyor.

- [ ] **T3.9** â€” Sohbet ekranÄ±: akÄ±ÅŸlÄ± yanÄ±t, dÃ¼ÅŸÃ¼nme, durdurma
  - Yer: `app/src/chat/`
  - BaÄŸÄ±mlÄ±: T3.13, T3.16
  - Bitti sayÄ±lÄ±r: YanÄ±t akarak gÃ¶rÃ¼nÃ¼yor; durdurma Ã§alÄ±ÅŸÄ±yor; testli.

- [ ] **T3.10** â€” Durum Ã§ubuÄŸu: kalan kota, kredi, yoÄŸun saat uyarÄ±sÄ±
  - Yer: `app/src/status/`
  - BaÄŸÄ±mlÄ±: T3.2, T3.13
  - Bitti sayÄ±lÄ±r: Kota baÅŸlÄ±ktan gÃ¼ncelleniyor; veri kaynaÄŸÄ± belli olmayan bilgi gÃ¶sterilmiyor (bkz. Ã–7); testli.

- [ ] **T3.11** â€” ArayÃ¼zde deÄŸiÅŸikliÄŸi geri alma
  - Yer: `app/src/chat/`
  - BaÄŸÄ±mlÄ±: T3.9, T3.15
  - Bitti sayÄ±lÄ±r: Son deÄŸiÅŸiklik hangi dosya olduÄŸu gÃ¶sterilerek tek tÄ±kla geri alÄ±nÄ±yor; testli.

### Orta

- [ ] **T3.12** â€” Tauri iskeleti ve gÃ¼venli yapÄ±landÄ±rma
  - Yer: `app/`, `Cargo.toml`
  - BaÄŸÄ±mlÄ±: T2.20
  - Bitti sayÄ±lÄ±r: SÄ±kÄ± CSP; uzak iÃ§erik yok; en az yetki; Tauri HTTP, shell ve updater eklentileri yok; Windows ve Linux'ta aÃ§Ä±lÄ±yor.

- [ ] **T3.13** â€” ArayÃ¼z ile Ã§ekirdek baÄŸlantÄ±sÄ± (Tauri komutlarÄ± ve olaylarÄ±)
  - Yer: `app/src-tauri/`
  - BaÄŸÄ±mlÄ±: T3.12
  - Bitti sayÄ±lÄ±r: Komut listesi dar; anahtar arayÃ¼ze geri dÃ¶ndÃ¼rÃ¼lmÃ¼yor; yerel HTTP sunucusu yok; testli.

- [ ] **T3.14** â€” Panodan `evren_llm_` anahtarÄ±nÄ± algÄ±lama
  - Yer: `app/src-tauri/`
  - BaÄŸÄ±mlÄ±: T3.4, T3.7
  - Bitti sayÄ±lÄ±r: Pano yalnÄ±zca sihirbazÄ±n o adÄ±mÄ±nda okunuyor; baÅŸka iÃ§erik saklanmÄ±yor; kaydetmeden Ã¶nce kullanÄ±cÄ± onaylÄ±yor.

- [ ] **T3.15** â€” Onay pencereleri (sade dille ne yapÄ±lacaÄŸÄ±)
  - Yer: `app/src/approval/`
  - BaÄŸÄ±mlÄ±: T3.13
  - Bitti sayÄ±lÄ±r: Dosya yolu ve deÄŸiÅŸiklik gÃ¶steriliyor; kapatmak "ret" sayÄ±lÄ±yor; onaysÄ±z iÅŸlem Ã§alÄ±ÅŸmÄ±yor; testli.

- [ ] **T3.16** â€” KullanÄ±m ÅŸartlarÄ± ekranÄ± ve sihirbazÄ±n tamamlanmasÄ±
  - Yer: `app/src/wizard/`
  - BaÄŸÄ±mlÄ±: T3.7, T3.13, T3.14
  - Bitti sayÄ±lÄ±r: Åart metni tam gÃ¶steriliyor; kutu Ã¶nceden iÅŸaretli deÄŸil; onaysÄ±z ilerlenemiyor; testli.

- [ ] **T3.17** â€” Model Ã§Ä±ktÄ±sÄ±nÄ± gÃ¼venli gÃ¶sterme
  - Yer: `app/src/chat/`
  - BaÄŸÄ±mlÄ±: T3.9
  - Bitti sayÄ±lÄ±r: Ham HTML Ã§alÄ±ÅŸmÄ±yor; uzak gÃ¶rsel yÃ¼klenmiyor; baÄŸlantÄ±lar adresi gÃ¶sterilip onayla aÃ§Ä±lÄ±yor; kÃ¶tÃ¼ Ã¶rneklerle testli.

- [ ] **T3.18** â€” Ã‡alÄ±ÅŸma klasÃ¶rÃ¼ seÃ§imi ve dosya sÃ¼rÃ¼kle-bÄ±rak
  - Yer: `app/`, `crates/core/src/paths.rs`
  - BaÄŸÄ±mlÄ±: T3.9, T3.15
  - Bitti sayÄ±lÄ±r: YalnÄ±zca kullanÄ±cÄ±nÄ±n seÃ§tiÄŸi dosya ve klasÃ¶re eriÅŸiliyor; kapsam ekranda gÃ¶rÃ¼nÃ¼yor; testli.

- [ ] **T3.19** â€” Faz 3 kapanÄ±ÅŸÄ±: doÄŸrulama, gÃ¼venlik gÃ¶zden geÃ§irmesi, belge gÃ¼ncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - BaÄŸÄ±mlÄ±: T3.1, T3.2, T3.3, T3.4, T3.5, T3.6, T3.7, T3.8, T3.9, T3.10, T3.11, T3.12, T3.13, T3.14, T3.15, T3.16, T3.17, T3.18
  - Bitti sayÄ±lÄ±r: Teknik olmayan bir test kullanÄ±cÄ±sÄ± yardÄ±m almadan kurulumu bitirip bir Excel iÅŸi yaptÄ±rmÄ±ÅŸ. CI yeÅŸil; yeni aÄŸ Ã§aÄŸrÄ±sÄ±, araÃ§ ve baÄŸÄ±mlÄ±lÄ±klar gÃ¶zden geÃ§irilmiÅŸ; faz tablosu gÃ¼ncel; Faz 4 gÃ¶revleri gÃ¶zden geÃ§irilmiÅŸ; insan onayÄ± verilmiÅŸ.

---

## Faz 4 â€” Skill sistemi

### Kolay

- [ ] **T4.1** â€” HazÄ±r skill: resmi yazÄ±
  - Yer: `skills/resmi-yazi/SKILL.md`
  - BaÄŸÄ±mlÄ±: T4.7
  - Bitti sayÄ±lÄ±r: Resmi YazÄ±ÅŸma YÃ¶netmeliÄŸi'nin gÃ¼ncel metni kaynak gÃ¶sterilmiÅŸ ve kullanÄ±cÄ±yla doÄŸrulanmÄ±ÅŸ. YÃ¼kleyici hatasÄ±z okuyor; Ã¶rneklerde gerÃ§ek kiÅŸisel veri yok; belge resmi Ã¼rÃ¼n izlenimi vermiyor.

- [ ] **T4.2** â€” HazÄ±r skill: dilekÃ§e
  - Yer: `skills/dilekce/SKILL.md`
  - BaÄŸÄ±mlÄ±: T4.7
  - Bitti sayÄ±lÄ±r: Zorunlu alanlar eksikse kullanÄ±cÄ±ya soruluyor. YÃ¼kleyici hatasÄ±z okuyor; Ã¶rneklerde gerÃ§ek kiÅŸisel veri yok; belge resmi Ã¼rÃ¼n izlenimi vermiyor.

- [ ] **T4.3** â€” HazÄ±r skill: tutanak
  - Yer: `skills/tutanak/SKILL.md`
  - BaÄŸÄ±mlÄ±: T4.7
  - Bitti sayÄ±lÄ±r: Tarih, yer, katÄ±lanlar ve imza alanlarÄ± var. YÃ¼kleyici hatasÄ±z okuyor; Ã¶rneklerde gerÃ§ek kiÅŸisel veri yok; belge resmi Ã¼rÃ¼n izlenimi vermiyor.

- [ ] **T4.4** â€” HazÄ±r skill: toplantÄ± tutanaÄŸÄ± / karar defteri
  - Yer: `skills/toplanti-karar/SKILL.md`
  - BaÄŸÄ±mlÄ±: T4.7
  - Bitti sayÄ±lÄ±r: GÃ¼ndem ve karar numaralandÄ±rmasÄ± var. YÃ¼kleyici hatasÄ±z okuyor; Ã¶rneklerde gerÃ§ek kiÅŸisel veri yok; belge resmi Ã¼rÃ¼n izlenimi vermiyor.

- [ ] **T4.5** â€” HazÄ±r skill: not Ã§izelgesi ve sÄ±nÄ±f listeleri
  - Yer: `skills/not-cizelgesi/SKILL.md`
  - BaÄŸÄ±mlÄ±: T4.7
  - Bitti sayÄ±lÄ±r: Ofis araÃ§larÄ±yla Ã¶rnek Ã§izelge Ã¼retilebiliyor. YÃ¼kleyici hatasÄ±z okuyor; Ã¶rneklerde gerÃ§ek kiÅŸisel veri yok; belge resmi Ã¼rÃ¼n izlenimi vermiyor.

- [ ] **T4.6** â€” HazÄ±r skill: BEP hazÄ±rlama
  - Yer: `skills/bep/SKILL.md`
  - BaÄŸÄ±mlÄ±: T4.7
  - Bitti sayÄ±lÄ±r: Ã–zel nitelikli veri uyarÄ±sÄ± var (bkz. Ã–9). YÃ¼kleyici hatasÄ±z okuyor; Ã¶rneklerde gerÃ§ek kiÅŸisel veri yok; belge resmi Ã¼rÃ¼n izlenimi vermiyor.

### Normal

- [ ] **T4.7** â€” `SKILL.md` ayrÄ±ÅŸtÄ±rÄ±cÄ± (OpenCode / Claude uyumlu Ã¼st bilgi)
  - Yer: `crates/core/src/skills/parse.rs`
  - BaÄŸÄ±mlÄ±: T3.19
  - Bitti sayÄ±lÄ±r: GeÃ§erli, eksik ve bozuk dosyalar testli; bilinmeyen alanlar hata vermiyor.

- [ ] **T4.8** â€” `skill` aracÄ±: gerektiÄŸinde tam iÃ§eriÄŸi yÃ¼kleme
  - Yer: `crates/core/src/skills/`
  - BaÄŸÄ±mlÄ±: T4.9
  - Bitti sayÄ±lÄ±r: BaÄŸlama yalnÄ±zca ad ve aÃ§Ä±klama giriyor; sÄ±ra sabit (Ã¶nbellek); yÃ¼kleme denetim kaydÄ±na yazÄ±lÄ±yor; testli.

### Orta

- [ ] **T4.9** â€” Skill keÅŸfi ve gÃ¼venli yÃ¼kleme (yalnÄ±zca yerel klasÃ¶rler)
  - Yer: `crates/core/src/skills/`
  - BaÄŸÄ±mlÄ±: T4.7
  - Bitti sayÄ±lÄ±r: URL kaynaÄŸÄ± yok; klasÃ¶r dÄ±ÅŸÄ± yol ve sembolik baÄŸlantÄ± reddediliyor; boyut sÄ±nÄ±rÄ± var; testli.

- [ ] **T4.10** â€” Skill'lerin aÄŸ eriÅŸimi ve ek yetki alamamasÄ±
  - Yer: `crates/policy`, `crates/core`
  - BaÄŸÄ±mlÄ±: T4.8
  - Bitti sayÄ±lÄ±r: Skill iÃ§eriÄŸi allowlist'i, onay seviyesini ve modu deÄŸiÅŸtiremiyor; betik Ã§alÄ±ÅŸtÄ±rÄ±lmÄ±yor; kÃ¶tÃ¼ niyetli Ã¶rnekle testli.

- [ ] **T4.11** â€” Skill ekleme / kaldÄ±rma arayÃ¼zÃ¼
  - Yer: `app/`, `crates/core`
  - BaÄŸÄ±mlÄ±: T4.9, T4.10
  - Bitti sayÄ±lÄ±r: Eklemeden Ã¶nce iÃ§erik ve gÃ¼ven uyarÄ±sÄ± gÃ¶steriliyor; yalnÄ±zca yerel dosyadan ekleniyor; yerleÅŸik skiller silinemiyor; testli.

- [ ] **T4.12** â€” Faz 4 kapanÄ±ÅŸÄ±: doÄŸrulama, gÃ¼venlik gÃ¶zden geÃ§irmesi, belge gÃ¼ncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - BaÄŸÄ±mlÄ±: T4.1, T4.2, T4.3, T4.4, T4.5, T4.6, T4.7, T4.8, T4.9, T4.10, T4.11
  - Bitti sayÄ±lÄ±r: HazÄ±r skillerin her biri arayÃ¼zden bir Ã¶rnek belge Ã¼retmiÅŸ. CI yeÅŸil; yeni aÄŸ Ã§aÄŸrÄ±sÄ±, araÃ§ ve baÄŸÄ±mlÄ±lÄ±klar gÃ¶zden geÃ§irilmiÅŸ; faz tablosu gÃ¼ncel; Faz 5 gÃ¶revleri gÃ¶zden geÃ§irilmiÅŸ; insan onayÄ± verilmiÅŸ.

---

## Faz 5 â€” AÃ§Ä±k Mod

### Kolay

- [ ] **T5.1** â€” AÃ§Ä±k Moda geÃ§iÅŸ uyarÄ± metni
  - Yer: `app/src/i18n/tr`
  - BaÄŸÄ±mlÄ±: T4.12
  - Bitti sayÄ±lÄ±r: "Verileriniz yurt dÄ±ÅŸÄ±ndaki sunuculara gidebilir." cÃ¼mlesi aynen yer alÄ±yor.

- [ ] **T5.2** â€” "AÃ§Ä±k Mod" durum rozeti
  - Yer: `app/src/components/`
  - BaÄŸÄ±mlÄ±: T5.6
  - Bitti sayÄ±lÄ±r: AÃ§Ä±k Modda sÃ¼rekli ve belirgin gÃ¶rÃ¼nÃ¼yor; testli.

### Normal

- [ ] **T5.3** â€” OpenAI uyumlu ek saÄŸlayÄ±cÄ±
  - Yer: `crates/providers/`
  - BaÄŸÄ±mlÄ±: T5.5
  - Not: SaÄŸlayÄ±cÄ± listesi iÃ§in bkz. Ã–8.
  - Bitti sayÄ±lÄ±r: YalnÄ±zca `open-providers` ile derleniyor; `policy` istemcisi kullanÄ±lÄ±yor; `wiremock` ile testli.

- [ ] **T5.4** â€” Anthropic uyumlu ek saÄŸlayÄ±cÄ±
  - Yer: `crates/providers/`
  - BaÄŸÄ±mlÄ±: T5.5
  - Not: SaÄŸlayÄ±cÄ± listesi iÃ§in bkz. Ã–8.
  - Bitti sayÄ±lÄ±r: AkÄ±ÅŸ ve araÃ§ Ã§aÄŸrÄ±sÄ± `wiremock` ile testli; yalnÄ±zca `open-providers` ile derleniyor.

### Orta

- [ ] **T5.5** â€” SaÄŸlayÄ±cÄ± soyutlamasÄ± ve `open-providers` Cargo feature'Ä±
  - Yer: `crates/core`, `crates/evren-client`, `crates/providers/`
  - BaÄŸÄ±mlÄ±: T4.12
  - Bitti sayÄ±lÄ±r: VarsayÄ±lan derlemede feature kapalÄ±; EVREN davranÄ±ÅŸÄ± deÄŸiÅŸmiyor; mevcut testler geÃ§iyor.

- [ ] **T5.6** â€” Mod deÄŸiÅŸtirme, yÃ¶netici kilidi ve aÃ§Ä±k onay
  - Yer: `crates/policy`, `app/`
  - BaÄŸÄ±mlÄ±: T5.1, T5.5
  - Bitti sayÄ±lÄ±r: VarsayÄ±lan gÃ¼venli; kilit varken aÃ§Ä±lamÄ±yor; uyarÄ± onaylanmadan geÃ§ilmiyor; geÃ§iÅŸ denetim kaydÄ±nda; testli.

- [ ] **T5.7** â€” SaÄŸlayÄ±cÄ± ayarlarÄ±, anahtar saklama ve allowlist
  - Yer: `crates/policy`, `crates/providers/`, `app/`
  - BaÄŸÄ±mlÄ±: T5.3, T5.4, T5.6
  - Bitti sayÄ±lÄ±r: Anahtarlar `keyring`'de; yalnÄ±zca kullanÄ±cÄ±nÄ±n eklediÄŸi saÄŸlayÄ±cÄ±nÄ±n adresine izin; gÃ¼venli moda dÃ¶nÃ¼nce kapanÄ±yor; testli.

- [ ] **T5.8** â€” Kamu derlemesinin feature'sÄ±z olduÄŸunu CI'da doÄŸrulama
  - Yer: `.github/workflows/`
  - BaÄŸÄ±mlÄ±: T5.5
  - Bitti sayÄ±lÄ±r: Her iki derleme CI'da; kamu derlemesine saÄŸlayÄ±cÄ± kodu veya adresi girerse CI kÄ±rÄ±lÄ±yor.

- [ ] **T5.9** â€” Faz 5 kapanÄ±ÅŸÄ±: doÄŸrulama, gÃ¼venlik gÃ¶zden geÃ§irmesi, belge gÃ¼ncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - BaÄŸÄ±mlÄ±: T5.1, T5.2, T5.3, T5.4, T5.5, T5.6, T5.7, T5.8
  - Bitti sayÄ±lÄ±r: Kamu derlemesinde AÃ§Ä±k Mod'un eriÅŸilemez olduÄŸu gÃ¶sterilmiÅŸ. CI yeÅŸil; yeni aÄŸ Ã§aÄŸrÄ±sÄ±, araÃ§ ve baÄŸÄ±mlÄ±lÄ±klar gÃ¶zden geÃ§irilmiÅŸ; faz tablosu gÃ¼ncel; Faz 6 gÃ¶revleri gÃ¶zden geÃ§irilmiÅŸ; insan onayÄ± verilmiÅŸ.

---

## Faz 6 â€” DaÄŸÄ±tÄ±m

### Kolay

- [ ] **T6.1** â€” SBOM Ã¼retimi
  - Yer: `.github/workflows/sbom.yml`
  - BaÄŸÄ±mlÄ±: T6.6
  - Bitti sayÄ±lÄ±r: Her sÃ¼rÃ¼me SBOM ekleniyor; Rust ve arayÃ¼z baÄŸÄ±mlÄ±lÄ±klarÄ± dahil.

- [ ] **T6.2** â€” BT birimleri iÃ§in kurulum ve `policy.toml` kÄ±lavuzu
  - Yer: `docs/BT_KILAVUZU.md`
  - BaÄŸÄ±mlÄ±: T6.7, T6.8
  - Bitti sayÄ±lÄ±r: Her ayar Ã¶rnekle anlatÄ±lmÄ±ÅŸ; Ã¶rnek dosya Ã§ekirdeÄŸin okuyucusuyla doÄŸrulanmÄ±ÅŸ; proxy ve CA adÄ±mlarÄ± var.

- [ ] **T6.3** â€” GPO ile toplu daÄŸÄ±tÄ±m dokÃ¼manÄ±
  - Yer: `docs/GPO.md`
  - BaÄŸÄ±mlÄ±: T6.7
  - Bitti sayÄ±lÄ±r: MSI ve `policy.toml` daÄŸÄ±tÄ±mÄ± adÄ±m adÄ±m; bir Windows alan ortamÄ±nda denenmiÅŸ veya denenmediÄŸi aÃ§Ä±kÃ§a yazÄ±lmÄ±ÅŸ.

- [ ] **T6.4** â€” SignPath Foundation baÅŸvuru hazÄ±rlÄ±ÄŸÄ±
  - Yer: `docs/SIGNPATH.md`
  - BaÄŸÄ±mlÄ±: T5.9
  - Bitti sayÄ±lÄ±r: BaÅŸvuru metni ve gereken koÅŸullar listelenmiÅŸ; baÅŸvuruyu kullanÄ±cÄ± kendisi gÃ¶nderiyor.

### Normal

- [ ] **T6.5** â€” Lisans ve baÄŸÄ±mlÄ±lÄ±k denetimi (`cargo-deny`)
  - Yer: `deny.toml`, `.github/workflows/`
  - BaÄŸÄ±mlÄ±: T5.9
  - Bitti sayÄ±lÄ±r: Uyumsuz lisans ve bilinen aÃ§Ä±k CI'Ä± kÄ±rÄ±yor.

- [ ] **T6.6** â€” GitHub Actions ile sÃ¼rÃ¼m derleme
  - Yer: `.github/workflows/release.yml`
  - BaÄŸÄ±mlÄ±: T6.5
  - Bitti sayÄ±lÄ±r: Etiketle Windows ve Linux Ã§Ä±ktÄ±larÄ± Ã¼retiliyor; kamu derlemesi `open-providers` olmadan.

- [ ] **T6.7** â€” Windows MSI paketi
  - Yer: `app/src-tauri/`
  - BaÄŸÄ±mlÄ±: T6.6
  - Bitti sayÄ±lÄ±r: Temiz Windows'ta kurulup kaldÄ±rÄ±lÄ±yor; yÃ¶netici `policy.toml` dosyasÄ± korunuyor.

- [ ] **T6.8** â€” Pardus / Debian `.deb` paketi
  - Yer: `app/src-tauri/`
  - BaÄŸÄ±mlÄ±: T6.6
  - Bitti sayÄ±lÄ±r: Temiz Pardus'ta kurulup kaldÄ±rÄ±lÄ±yor; anahtar zinciri Ã§alÄ±ÅŸÄ±yor.

### Orta

- [ ] **T6.9** â€” Sigstore / cosign imzasÄ± ve SLSA provenance
  - Yer: `.github/workflows/release.yml`
  - BaÄŸÄ±mlÄ±: T6.7, T6.8
  - Bitti sayÄ±lÄ±r: Ä°mza ve provenance belgelenen komutla doÄŸrulanÄ±yor; iÅŸ akÄ±ÅŸÄ± en az yetkiyle.

- [ ] **T6.10** â€” Windows kod imzasÄ±
  - Yer: `.github/workflows/release.yml`
  - BaÄŸÄ±mlÄ±: T6.4, T6.7
  - Bitti sayÄ±lÄ±r: MSI ve Ã§alÄ±ÅŸtÄ±rÄ±labilir dosya imzalÄ±; imza sÄ±rrÄ± depoda veya logda yok.

- [ ] **T6.11** â€” Ä°mza doÄŸrulamalÄ± gÃ¼ncelleme (yalnÄ±zca GitHub Releases)
  - Yer: `crates/policy`, `app/`
  - BaÄŸÄ±mlÄ±: T6.9
  - Not: **Ã–10 yanÄ±tlanmadan baÅŸlanmaz:** GitHub'a istek, GÃ¼venli Mod ilkesiyle Ã§eliÅŸiyor.
  - Bitti sayÄ±lÄ±r: Ä°mzasÄ±z veya eski sÃ¼rÃ¼m reddediliyor; kullanÄ±cÄ± onayÄ± olmadan kurulmuyor; yÃ¶netici kapatabiliyor; testli.

- [ ] **T6.12** â€” Faz 6 kapanÄ±ÅŸÄ±: doÄŸrulama, gÃ¼venlik gÃ¶zden geÃ§irmesi, belge gÃ¼ncellemesi
  - Yer: `docs/PLAN.md`, `AGENTS.md`, `docs/TASKS.md`
  - BaÄŸÄ±mlÄ±: T6.1, T6.2, T6.3, T6.4, T6.5, T6.6, T6.7, T6.8, T6.9, T6.10, T6.11
  - Bitti sayÄ±lÄ±r: Ä°mzalÄ± sÃ¼rÃ¼m iki iÅŸletim sisteminde temiz makineye kurulmuÅŸ. CI yeÅŸil; yeni aÄŸ Ã§aÄŸrÄ±sÄ±, araÃ§ ve baÄŸÄ±mlÄ±lÄ±klar gÃ¶zden geÃ§irilmiÅŸ; faz tablosu gÃ¼ncel; insan onayÄ± verilmiÅŸ.

---

## GÃ¶zden geÃ§irme Ã¶nerileri

AÅŸaÄŸÄ±dakiler karar bekliyor. HiÃ§bir gÃ¶rev silinmedi, `docs/PLAN.md` deÄŸiÅŸtirilmedi.

### Sorular (gÃ¶revlerle ilgili)

- **Ã–1.** *(YanÄ±tlandÄ± 2026-12-03: submodule olsun, T0.10.)*
- **Ã–2.** T2.16â€“T2.17: Ofis araÃ§larÄ± MCP Ã¼zerinden mi, doÄŸrudan Rust Ã§aÄŸrÄ±sÄ±yla mÄ± baÄŸlansÄ±n? DoÄŸrudan Ã§aÄŸrÄ± daha basit ve saldÄ±rÄ± yÃ¼zeyi kÃ¼Ã§Ã¼k; MCP `PLAN.md`'de yazÄ±yor.
- **Ã–3.** T1.26 (ÅŸifreli geÃ§miÅŸ) Faz 1 iÃ§in gerekli mi, Faz 3'e ertelensin mi? Ertelenirse o zamana kadar geÃ§miÅŸ hiÃ§ saklanmamalÄ±.
- **Ã–4.** T1.34 (model Ã¶lÃ§Ã¼m seti) Faz 1 kapanÄ±ÅŸÄ±nÄ± beklemeli mi, yoksa isteÄŸe baÄŸlÄ± mÄ± olsun?
- **Ã–5.** Dosya arama (grep / glob) ve dosya silme aracÄ± istiyor musun? `PLAN.md`'de yok, gÃ¶rev aÃ§madÄ±m.
- **Ã–6.** Faz 3 arayÃ¼z teknolojisi ne olsun (dÃ¼z TypeScript, Svelte, SolidJS, React veya Rust tabanlÄ±)? T3.12'den Ã¶nce karar gerekli.
- **Ã–7.** Kredi bakiyesi ve "yoÄŸun saat" bilgisi hangi EVREN uÃ§ noktasÄ±ndan geliyor? `AGENTS.md` Â§6'da yalnÄ±zca gÃ¼nlÃ¼k token baÅŸlÄ±ÄŸÄ± var.
- **Ã–8.** Faz 5'te hangi saÄŸlayÄ±cÄ±lar desteklensin? T5.3â€“T5.4 yalnÄ±zca OpenAI ve Anthropic uyumlu genel istemcileri kapsÄ±yor.
- **Ã–9.** BEP, Ã¶ÄŸrencilerin saÄŸlÄ±k ve engellilik bilgisini iÃ§erir; `masking` bunlarÄ± tanÄ±maz. Ad, adres ve saÄŸlÄ±k verisi iÃ§in uyarÄ± yeterli mi, ek maskeleme gÃ¶revi aÃ§Ä±lsÄ±n mÄ±?
- **Ã–10.** GÃ¼ncelleme denetimi GitHub'a istek demek; "GÃ¼venli Modda veri yalnÄ±zca EVREN'e gider" ilkesiyle Ã§eliÅŸiyor. SeÃ§enekler: gÃ¼venli modda kapalÄ± (BT elle gÃ¼nceller) / yalnÄ±zca kullanÄ±cÄ± isteyince, veri gÃ¶ndermeden / yÃ¶netici izniyle.

### PLAN.md iÃ§in Ã¶nerilen deÄŸiÅŸiklikler

- Faz 0: `sst/opencode` adresi `anomalyco/opencode` olarak gÃ¼ncellensin (`AGENTS.md` Â§3 de).
- Faz 1.2: `GET /v1/requests/{id}` durum sorgusu eklensin.
- Faz 1.3: baÄŸlam sÄ±nÄ±rÄ± yÃ¶netimi, durdurma, araÃ§ Ã§Ä±ktÄ±sÄ± sÄ±nÄ±rÄ± ve metin kodlamasÄ± maddeleri eklensin (T1.30â€“T1.33).
- Faz 1.3: "onay kayÄ±t defterinde merkezi olarak uygulanÄ±r" ilkesi yazÄ±lsÄ±n (`docs/REFERENCE_NOTES.md` Â§2â€“3).
- Faz 2: gÃ¼venilmeyen dosya sÄ±nÄ±rlarÄ± (T2.18) ve OCR iÃ§in aÃ§Ä±k onay (T2.19) eklensin; maskelemenin neleri kapsamadÄ±ÄŸÄ± yazÄ±lsÄ±n.
- Faz 3: model Ã§Ä±ktÄ±sÄ±nÄ± gÃ¼venli gÃ¶sterme (T3.17) ve geri alma dÃ¼ÄŸmesi (T3.11) eklensin.
- Faz 6: `cargo-deny` denetimi (T6.5) eklensin; gÃ¼ncelleme maddesi Ã–10 kararÄ±na gÃ¶re netleÅŸsin.
- "SÃ¼rekli iÅŸler": faz gÃ¼venlik gÃ¶zden geÃ§irmesi, kapanÄ±ÅŸ gÃ¶revlerinin koÅŸulu olarak anÄ±lsÄ±n.
