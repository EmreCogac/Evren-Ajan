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
│   └── mcp-office/         # Excel (xlsx/ods), Word (docx), PDF/OCR araçları
├── app/                    # Tauri masaüstü arayüzü (Faz 3)
├── skills/                 # Hazır skiller (SKILL.md formatı)
├── docs/
│   └── PLAN.md             # Faz planı ve ilerleme
├── AGENTS.md
└── CLAUDE.md
```

---

## 4. Faz planı

Her seferinde **yalnızca aktif faz** üzerinde çalış. Sonraki fazın işine başlama.

| Faz | Kapsam | Durum |
|---|---|---|
| 0 | Repo, lisans, README, klasör yapısı | ⏳ Aktif |
| 1 | Rust çekirdek: `evren-client`, ajan döngüsü, dosya araçları, `policy`, CLI ile test | Bekliyor |
| 2 | Ofis araçları: Excel, Word, ODS, OCR, `masking` | Bekliyor |
| 3 | Tauri masaüstü uygulama, kurulum sihirbazı, Türkçe arayüz | Bekliyor |
| 4 | Skill sistemi ve hazır skiller | Bekliyor |
| 5 | Açık Mod (OpenCode sağlayıcıları, varsayılan kapalı) | Bekliyor |
| 6 | Dağıtım: imzalı sürümler, MSI, Pardus deb, güncelleme, `policy.toml` | Bekliyor |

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

1. Görevi al, aktif fazla ilgili olduğunu doğrula.
2. Gerekirse `reference/opencode` içinde ilgili kısmı oku ve davranışı anla. Kodu kopyalama, Rust'a uygun şekilde yeniden tasarla.
3. Küçük ve test edilebilir adımlarla ilerle.
4. Bitirince format, clippy ve testleri çalıştır.
5. Ne yaptığını, neyi test ettiğini ve açık kalan konuları kısa bir özetle bildir.

Emin olmadığın bir güvenlik veya kapsam kararında tahmin yürütme, **sor**.
