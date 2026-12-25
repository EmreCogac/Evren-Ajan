# AGENTS.md — Evren AI Ajan (Gayriresmi)

Bu dosya, bu repoda çalışan tüm yapay zekâ kodlama ajanları (Claude Code, OpenCode, Codex vb.) için tek kaynak talimat dosyasıdır. Her oturumun başında baştan sona oku.

---

## 1. Proje nedir?

Memurların, müdürlerin ve öğretmenlerin günlük işlerini (Excel, Word, resmi yazı, tutanak, dilekçe, çizelge vb.) yapay zekâ ile yapabilmesi için **açık kaynaklı ve ücretsiz** bir masaüstü ajanıdır.

- Varsayılan model sağlayıcısı: **EVREN LLM API** (yurt içi, OpenAI/Anthropic uyumlu geçit).
- OpenCode (MIT) temel alınmıştır, ancak **tamamı Rust ile sıfırdan yazılır**. OpenCode yalnızca referanstır.
- Proje **resmi değildir**. Hiçbir kod, metin veya arayüz projeyi devletin, SSB'nin ya da EVREN platformunun resmi ürünü gibi sunmamalıdır.
- Hedef kullanıcı teknik değildir: terminal bilmez, hata mesajını okuyup anlaması gerekir.

---

## 2. Değişmez ilkeler (öncelik sırasıyla)

1. **Güvenlik ve veri gizliliği her şeyin önündedir.** Kamu kurumlarında kullanılacak; veri sızıntısı kabul edilemez.
2. **Güvenli Mod varsayılandır.** Güvenli Modda veri yalnızca EVREN'e gider, başka hiçbir yere gitmez.
3. **Kullanıcıdan hiçbir şey satın alınmaz.** Ödeme, abonelik, reklam, telemetri yoktur.
4. **Basitlik.** Teknik olmayan biri her adımı anlayabilmelidir.
5. **Açık kaynak ve denetlenebilirlik.** Her davranış koddan okunabilir olmalıdır.

Bu ilkelerle çelişen bir görev gelirse **uygulama, durup kullanıcıya sor.**

---

## 3. Klasör yapısı

```
evren-ajan/
├── reference/opencode/     # SALT OKUNUR. sst/opencode (TypeScript). Asla değiştirme.
├── crates/
│   ├── evren-client/       # EVREN API istemcisi (SSE, hatalar, terms, kota)
│   ├── core/               # Ajan döngüsü, araç sistemi, skill yükleyici
│   ├── policy/             # Güvenli mod, host allowlist, onay, denetim kaydı
│   ├── masking/            # TC kimlik no, IBAN vb. maskeleme
│   ├── cli/                # Komut satırı arayüzü: `evren-ajan` ikilisi
│   └── mcp-office/         # Excel (xlsx/ods), Word (docx), PDF/OCR araçları
├── app/                    # Tauri masaüstü arayüzü (Faz 3)
├── skills/                 # Hazır skiller (SKILL.md formatı)
├── docs/
│   ├── PLAN.md             # Faz planı ve ilerleme
│   ├── REFERENCE_NOTES.md  # OpenCode inceleme notları
│   ├── notes/              # Görev notları (bkz. §9)
│   └── TASKS.md            # Görev listesi ve durumları (bkz. §9)
├── AGENTS.md
└── CLAUDE.md
```

### Referans klasörü eksikse

`reference/opencode` bir git submodule'üdür. Klasör **yoksa veya boşsa** ve görevin için gerekiyorsa, repo kökünde şunu çalıştır (klasörü kendisi oluşturur):

```
git submodule update --init --depth 1 reference/opencode
```

`.gitmodules` dosyası veya içindeki `reference/opencode` kaydı yoksa:

```
git submodule add --depth 1 https://github.com/anomalyco/opencode.git reference/opencode
```

Bu ikinci komut repoyu değiştirir (`.gitmodules`); görev işine karıştırma, kullanıcıya bildir.

- İndirme, `reference/` altına yazma yasağının tek istisnasıdır; indirilen dosyalar yine salt okunurdur.
- Klasör doluysa hiçbir şey yapma. Sürümü yükseltme (`--remote` kullanma).
- Klasör dolu ama bozuksa veya komut hata verirse **hiçbir şeyi silme**; dur ve kullanıcıya sor.

---

## 4. Faz planı

Her seferinde **yalnızca aktif faz** üzerinde çalış. Sonraki fazın işine başlama.

| Faz | Kapsam | Durum |
|---|---|---|
| 0 | Repo, lisans, README, klasör yapısı | ✅ Tamamlandı |
| 1 | Rust çekirdek: `evren-client`, ajan döngüsü, dosya araçları, `policy`, CLI ile test | ✅ Tamamlandı |
| 2 | Ofis araçları: Excel, Word, ODS, OCR, `masking` | ⏳ Aktif |
| 3 | Tauri masaüstü uygulama, kurulum sihirbazı, Türkçe arayüz | Bekliyor |
| 4 | Skill sistemi ve hazır skiller | Bekliyor |
| 5 | Açık Mod (OpenCode sağlayıcıları, varsayılan kapalı) | Bekliyor |
| 6 | Dağıtım: imzalı sürümler, MSI, Pardus deb, güncelleme, `policy.toml` | Bekliyor |
| 7 | Ekran yardımcısı: seçilen uygulamada onaylı tıklama ve yazma (varsayılan kapalı) | Bekliyor |

Bir faz bittiğinde bu tabloyu ve `docs/PLAN.md` dosyasını güncelle.

---

## 5. Kesin kurallar

### Yapma
- `reference/` altındaki hiçbir dosyayı değiştirme, silme veya taşıma.
- Allowlist'ten geçmeyen **hiçbir ağ çağrısı** ekleme. Tüm HTTP istekleri `policy` crate'indeki tek istemciden geçer.
- Telemetri, analitik, çökme raporu gönderimi, uzak loglama ekleme.
- OpenCode'un `/share`, models.dev, otomatik güncelleme veya dış sunucu çağrılarını taşıma.
- API anahtarını, token'ı veya kullanıcı verisini loglara, hata mesajlarına ya da düz dosyaya yazma.
- Kullanıcının e-Devlet bilgisini, şifresini veya oturum çerezini isteme ya da işleme.
- EVREN kullanım şartlarını kullanıcı adına otomatik kabul etme.
- Güvenli Modu kapatan, atlatan veya zayıflatan bir değişiklik yapma.
- Projeyi resmi gibi gösteren metin, logo veya ifade kullanma.
- Testi geçmeyen kodu "bitti" olarak bildirme.

### Yap
- Her yeni araç için onay seviyesi tanımla (okuma: otomatik, yazma/silme/komut: kullanıcı onayı).
- Ajanın yaptığı her işlemi denetim kaydına yaz (zaman, araç, hedef; içerik değil).
- Modele gönderilmeden önce metinleri `masking` katmanından geçir (Faz 2'den itibaren).
- Kullanıcıya görünen tüm metinleri **Türkçe**, sade ve suçlamayan bir dille yaz.
- Kod içi isimlendirme, yorum ve commit mesajları **İngilizce** olsun.

---

## 6. EVREN API — bilinmesi gerekenler

- Temel adres: `https://evren-llmapi.ssyz.org.tr/v1` (OpenAI uyumlu). Anthropic istemcileri için `/v1` olmadan.
- Kimlik: `Authorization: Bearer evren_llm_...` veya `X-API-Key`. Yalnızca biri gönderilir. `evren_plt_` önekli anahtarlar bu geçitte geçersizdir.
- İlk çağrıdan önce kullanım şartları: `GET /v1/terms/status` → `GET /v1/terms/text` → kullanıcı onayı → `POST /v1/terms/accept {"version": n}`.
- Model listesi: `GET /v1/models`. Araç çağrısı için yalnızca `capabilities.tools == true` olan modeller.
- Akış (SSE):
  - Düşünme metni `delta.reasoning` veya `delta.reasoning_content` alanında gelir.
  - `:` ile başlayan satırlar keep-alive yorumlarıdır; JSON ayrıştırmaya sokma, atla.
  - Okuma zaman aşımı en az 120 saniye.
- Düşünen modellerde `max_tokens` en az 2048 (öneri 4096). Düşünme gerekmiyorsa `thinking: false`.
- Responses API yanıtları sunucuda 7 gün saklanır. Güvenli Modda `store: false` gönder veya `/v1/chat/completions` kullan.
- Önbellek indirimi için sistem istemi ve araç tanımları her turda **birebir aynı** kalmalı.
- İçerikte geçen `<think>` / `</think>` etiketlerini kaçışla (`<\/think>`).
- Görsel ve video yalnızca base64 data URI olarak gönderilir; URL kabul edilmez.
- Hata yönetimi:
  - Kararı her zaman `error.code` ile ver, mesaj metniyle değil.
  - `429`: `Retry-After` kadar bekle, sonra tekrar dene.
  - `503 model_capacity_exhausted` / `service_busy`: kısa bekleyip tekrar dene.
  - `503 execution_unknown`: **otomatik tekrar deneme** (araç iki kez çalışabilir); `GET /v1/requests/{id}` ile durumu sorgula.
  - `403 terms_not_accepted`: şartlar akışını başlat.
  - `402 insufficient_credits`: kullanıcıyı Kredi Merkezi'ne yönlendir.
  - Bağlantı hiç kurulamıyorsa: "EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. Sorun sürerse BT birimine veya amirine bildir."
- Kalan kota her yanıtta `x-evren-daily-remaining-tokens` başlığında gelir; arayüzde göster.

---

## 7. Teknik standartlar

- Rust edition 2024, stable toolchain.
- Async: `tokio`. HTTP: `reqwest` (rustls). Hata tipleri: `thiserror` (kütüphane), `anyhow` (uygulama). Loglama: `tracing`.
- Anahtar saklama: `keyring` crate'i (işletim sistemi anahtar zinciri).
- `unsafe` kod yasak; zorunluysa gerekçesini yorumla yaz ve kullanıcıya sor.
- Her crate için:
  - `cargo fmt` temiz
  - `cargo clippy -- -D warnings` temiz
  - `cargo test` geçiyor
  - Yeni bağımlılık eklerken `cargo audit` çalıştır ve lisansının MIT/Apache-2.0 uyumlu olduğunu doğrula
- Ağ çağrısı yapan kodlar için testlerde gerçek API değil, mock sunucu (`wiremock`) kullan.
- Hedef platformlar: Windows ve Linux (Pardus dahil). Platforma özel kodu `cfg` ile ayır.

---

## 8. Çalışma şekli

1. `git pull --rebase origin main` çalıştır, `docs/TASKS.md` dosyasını oku.
2. "Görev akışı"na (§9) göre **tek bir** görev seç, aktif fazda olduğunu doğrula, sahiplen, bağımlı olduğu görevlerin notlarını oku ve görev dalını aç.
3. Gerekirse `reference/opencode` içinde ilgili kısmı oku ve davranışı anla. Kodu kopyalama, Rust'a uygun şekilde yeniden tasarla.
4. Küçük ve test edilebilir adımlarla ilerle.
5. Bitirince format, clippy ve testleri çalıştır; görevi §9'a göre kapat.
6. Ne yaptığını, neyi test ettiğini ve açık kalan konuları kısa bir özetle bildir.

Emin olmadığın bir güvenlik veya kapsam kararında tahmin yürütme, **sor**.

---

## 9. Görev akışı

Birden fazla ajan aynı repoda çalışabilir. Görevler `docs/TASKS.md` dosyasındadır; durum işaretleri ve zorluk seviyeleri de orada açıklanır.

### Genel kurallar

- **Her düzenlemeden önce ZORUNLU:** `git pull --rebase origin main`. Kaydedilmemiş değişiklik varken `--autostash` ekle.
- Bir oturumda **tek görev** üzerinde çalış.
- **Asla force push yapma** (`--force`, `--force-with-lease` dahil). Çakışmayı güvenle çözemiyorsan dur ve kullanıcıya sor.
- Ajan adı biçimi `<araç>/<model>` şeklindedir (örn. `claude-code/opus-5.5`, `opencode/glm-5.3`, `codex/deepseek-v4.1-flash`). `AGENT_NAME` ortam değişkeni tanımlıysa onu kullan.
- Her görev commit'inin (sahiplenme ve kapatma dahil) sonuna şu satırı ekle: `Agent: <ajan-adı>`
- Görev sırasında yeni bir iş fark edersen **kendin yapma**; `docs/TASKS.md`'ye sıradaki kimlikle, tüm alanlarıyla yeni görev olarak ekle.

### 1. Görev seçme

`docs/TASKS.md`'de dosya sırasına göre; **aktif fazda** olan, boşta (`[ ]`) ve tüm bağımlılıkları `[x]` olan **ilk** görevi al. Uygun görev yoksa dur ve kullanıcıya bildir.

Yeni göreve başlarken **yalnızca bağımlı olduğu görevlerin** notlarını (`docs/notes/<görev-kimliği>.md`) oku; tüm notları okuma. Notu olmayan bağımlılık atlanır.

### 2. Sahiplenme (`main` üzerinde)

1. `git switch main` ve `git pull --rebase origin main`.
2. Görevi hemen `[~]` yap, satır sonuna `— Ajan: <ajan-adı> · <tarih>` yaz.
3. **Yalnızca bu değişikliği** commit et (`chore(tasks): claim T1.4`) ve `git push origin main`.
4. Push reddedilirse `git pull --rebase origin main` yap. Sonra `git show origin/main:docs/TASKS.md` ile görevin durumuna bak. Görev artık `[ ]` değilse (yazan ajan adı seninkiyle aynı olsa bile) görev başkasınındır: rebase çakışmayla durduysa `git rebase --skip` ile yalnızca kendi sahiplenme commit'ini bırak ve başka görev seç. Görev hâlâ boştaysa tekrar push et.

### 3. Çalışma (görev dalında)

Her görev için ayrı dal aç: `task/T1.4-kisa-ad`. Kod değişiklikleri doğrudan `main`'e yazılmaz.

### 4. Bitirme

1. `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test` çalıştır. Biri başarısızsa görev bitmemiştir.
2. İşi görev dalında commit et. Görevin bir `docs/PLAN.md` maddesini tamamen bitiriyorsa o kutucuğu da işaretle.
3. `git pull --rebase origin main`; yeni commit geldiyse kontrolleri yeniden çalıştır.
4. Zorluk seviyesine göre kapat:

**Kolay ve Normal → `[x]`**

1. `git switch main`, `git pull --rebase origin main`, `git merge --ff-only task/...` (ileri sarma olmuyorsa dala dönüp 3. adımı tekrarla).
2. İş commit'inin hash'ini al; görevi `[x]` yap: `— Ajan: <ajan-adı> · <tarih> · <commit hash>`. Görev notunu yaz.
3. İkisini aynı commit'te gönder (`chore(tasks): complete T1.4`), `git pull --rebase origin main`, `git push origin main`.
4. Rebase iş commit'inin hash'ini değiştirdiyse `TASKS.md` ve nottaki hash'i ek bir commit ile düzelt.

**Orta → `[!]` (insan onayı gerekir)**

1. Dalı push et: `git push -u origin task/...`. **Kod `main`'e birleştirilmez.**
2. `main`'e dön, `git pull --rebase origin main`; `TASKS.md`'de görevi `[!]` yap: `— Ajan: <ajan-adı> · <tarih> · <commit hash>`. Görev notunu yaz. `main`'e yalnızca bu iki dosya girer.
3. İkisini aynı commit'te gönder (`chore(tasks): request approval T1.4`), `git pull --rebase origin main`, `git push origin main`.
4. Kullanıcıya hangi dalı incelemesi gerektiğini bildir ve dur.

Bir ajan kendi başına `[!]` görevi onaylayamaz. İnsan açıkça onaylayınca dal `main`'e birleştirilir (`git merge --no-ff`) ve görev `[x]` yapılır; ajan adı korunur. Düzeltme istenirse aynı dalda çalışılır. Push edilmiş dal rebase edilmez (force push gerektirir); dalı güncellemek için `git pull --no-rebase origin main` kullan. Bu, "her düzenlemeden önce" kuralının tek istisnasıdır.

### 5. Görev notu

Her görev bitiminde ajan `docs/notes/<görev-kimliği>.md` dosyasına kısa bir not yazar (örn. `docs/notes/T1.4.md`).

- **Sınır:** en fazla 25 satır, her satır en fazla 100 karakter.
- Madde madde yaz; gereksiz açıklama yok.
- Boş kalan başlık yazılmaz.
- Kod kopyalanmaz, yalnızca dosya yolu verilir.
- Not, görevin `[x]` / `[!]` işaretiyle **aynı commit'te** gönderilir.

Sabit şablon:

```markdown
# T1.4 — <görev adı>
Ajan: <ajan-adı> · <tarih> · <commit hash>
## Yapılan
## Değişen dosyalar
## Kararlar
## Eksik / risk
## Sonraki ajan için
```
