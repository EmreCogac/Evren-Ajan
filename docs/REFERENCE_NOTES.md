# REFERENCE_NOTES.md — OpenCode inceleme notları

İncelenen sürüm: `reference/opencode` @ `20828e9f1c0e` (`anomalyco/opencode`, 2026-12-03). Bu bir **statik okumadır**: kod çalıştırılmadı, değiştirilmedi. Dosyaların tamamı okunmadı; ana akışlar ve dış bağlantılar tarandı. Kod kopyalanmaz, davranış Rust'ta yeniden tasarlanır.

Aşağıdaki yollar aksi belirtilmedikçe `reference/opencode/` köküne görelidir.

## Genel yapı

- Güncel sürüm (V2) TypeScript + `effect` kütüphanesiyle yazılmış; eski `packages/opencode` klasörü yok.
- Çekirdek `packages/core`, model protokolleri `packages/ai`, HTTP API `packages/server` + `packages/protocol`.
- Arayüzler (`tui`, `app`, `desktop`) sunucunun istemcisi.
- `packages/cli-rs`: Rust ile yazılmış CLI/TUI; TypeScript sunucuya HTTP ile bağlanıyor, README'sine göre henüz dağıtılmıyor.
- `services/`: OpenCode'un bulut hizmetleri. Bizde karşılığı yok.

## 1. Ajan döngüsü

**Dosyalar** (`packages/core/src/session/`): `runner/llm.ts`, `runner/step.ts`, `runner/retry.ts`, `runner/max-steps.ts`, `runner/to-llm-message.ts`, `runner/publish-stream-event.ts`, `run-coordinator.ts`, `inbox.ts`, `prompt.ts`, `context.ts`, `model-request.ts`, `compaction.ts`, `system-prompt.ts`, `runner/prompt/system.txt`

**Nasıl çalışıyor**
1. Kullanıcı girdisi "gelen kutusu"na yazılır. `run-coordinator.ts` her oturum için aynı anda tek yürütme sağlar.
2. `runner/llm.ts` döngüsü: bağlamı hazırla → girdiyi al → gerekirse bağlamı özetle → modele istek at.
3. `runner/step.ts` akışı okur; araç çağrıları akış sürerken başlatılır, sonuçlar kalıcı yazılır.
4. Araç sonucu varsa yeni adım; yoksa tur biter.

**Almaya değer davranışlar**
- Adım sınırı dolunca araç tanımları korunur, `toolChoice: none` ile yalnızca metin istenir (önbellek bozulmaz).
- Çıktı sınırına takılan yanıt "devam et" mesajıyla sürdürülür; üç kez üst üste olursa hata.
- Çökme sonrası yarım kalan araç çağrıları "kesildi" olarak kapatılır, **yeniden çalıştırılmaz**.
- Bağlam taşarsa özetleme yapılır (`compaction.ts`, 1300+ satır; bize çok daha sade hali gerekir).
- Model tekrar denemelerinde `Retry-After` üst sınırı 15 dakika (`packages/core/src/model-retry.ts`).

**Karşılığı:** `crates/core` · Faz 1

## 2. Araç sistemi

**Dosyalar:** `packages/core/src/tool.ts`, `tool/AGENTS.md`, `tool/runtime.ts`, `tool-output.ts`, `file-access.ts`, `file-mutation.ts`, `snapshot.ts`; yerleşik araçlar `tool/plugin/` (`read`, `write`, `edit`, `patch`, `glob`, `grep`, `shell`, `webfetch`, `websearch`, `subagent`, `skill`, `question`, `todo` ve diğerleri)

**Nasıl çalışıyor**
- Her araç ad, girdi/çıktı şeması ve yürütücüden oluşan tek nesne; kayıt defterine eklenir.
- Her model isteği, o anki araç listesinin bir anlık kopyasını kullanır.
- **Kayıt defteri izin denetlemez.** İzni her araç kendi içinde `permission.assert` ile ister.
- Uzun çıktı 2000 satır / 50 KiB ile kırpılır; tamamı 7 gün diskte tutulur (`tool-output.ts`).
- `edit` aracı birebir metin değiştirir, CRLF satır sonlarını korur (`tool/plugin/edit.ts`).
- Dosya yazmaları dosya bazında sıraya alınır (`file-mutation.ts`).

**Bizim için:** Onay denetimi araçlara bırakılmamalı; kayıt defteri / döngü merkezi ve "varsayılan ret" olarak uygulamalı. Kırpılan çıktının tamamını diske düz metin yazmamalıyız.

**Karşılığı:** `crates/core` (araçlar, kayıt, anlık görüntü) · Faz 1; ofis araçları `crates/mcp-office` · Faz 2

## 3. Onay / izin sistemi

**Dosyalar:** `packages/core/src/permission.ts`, `permission/policy.ts`, `permission/saved.ts`, `permission/sql.ts`, `managed-policy.ts`, `config/plugin/policy.ts`, `shell/scan.ts`, `shell/permissions.ts`, `packages/schema/src/agent.ts`, `plugin/agent.ts`

**Nasıl çalışıyor**
- Kural: `{ action, resource, effect: allow | ask | deny }`, joker karakterli; son eşleşen kazanır.
- Kayıtlı "her zaman izin ver" yanıtları yalnızca `ask` durumunu çözer, `deny`'ı ezmez.
- Yönetilen politika (`policies`) aracı tamamen engelleyebilir veya onaya zorlayabilir.
- Kabuk komutları ayrıştırılıp incelenir (`shell/scan.ts`).
- Windows/macOS'ta yol kuralları büyük-küçük harf duyarsız eşleştirilir.

**Dikkat:** Varsayılan ajan izni `*` → `allow`; yalnızca `.env` okuması `ask` (`packages/schema/src/agent.ts`). **Bu varsayılan taşınmaz.** Bizde okuma otomatik; yazma, silme ve komut onaylı.

**Karşılığı:** `crates/policy` · Faz 1 (onay, yönetici kilidi, denetim kaydı)

## 4. MCP

**Dosyalar:** `packages/core/src/mcp/` (`index.ts`, `client.ts`, `connection.ts`, `stdio.ts`, `pool.ts`, `lifecycle.ts`, `resilience.ts`, `oauth.ts`, `instructions.ts`), `tool/mcp.ts`, `config/plugin/mcp.ts`

**Nasıl çalışıyor**
- Hem yerel süreç (stdio) hem uzak (HTTP, OAuth) sunucular desteklenir; `@modelcontextprotocol/client` kullanılır.
- MCP araçları aynı kayıt defterine eklenir; çağrıdan önce izin istenir (`tool/mcp.ts`).
- Sunucuların gönderdiği yönergeler sistem bağlamına eklenir.

**Bizim için:** Güvenli Modda yalnızca yerleşik `mcp-office`. Uzak sunucu, OAuth ve kullanıcının eklediği süreçler yok. Sunucu yönergeleri güvenilmeyen metin sayılmalı.

**Karşılığı:** `crates/mcp-office` + `crates/core` istemcisi · Faz 2

## 5. Skill yükleyici

**Dosyalar:** `packages/core/src/skill.ts`, `skill/discovery.ts`, `skill/instructions.ts`, `config/plugin/skill.ts`, `config/plugin/skill-scan.ts`, `config/plugin/skill-file.ts`, `tool/plugin/skill.ts`

**Nasıl çalışıyor**
- Klasör, URL ve gömülü kaynaklardan `SKILL.md` toplanır; `.claude/skills` ve `.agents/skills` de okunur.
- Bağlama yalnızca kimlik, ad ve açıklama girer; tam içerik `skill` aracıyla, izinle yüklenir.
- Dosya değişiklikleri izlenip yeniden taranır.
- URL kaynağı dosya indirir; yol güvenliği `isSafeSegment` / `isSafeRelativePath` ile denetlenir.

**Bizim için:** Aşamalı yükleme alınır. URL kaynağı alınmaz. Yol güvenliği testleri örnek alınır.

**Karşılığı:** `crates/core` (yükleyici), `skills/` · Faz 4

## 6. Oturum saklama

**Dosyalar:** `packages/core/src/database/` (`database.ts`, `migration.ts`, `schema.sql.ts`), `session/sql.ts`, `session/store.ts`, `session/projector.ts`, `session/history.ts`, `session/revert.ts`, `snapshot.ts`, `credential.ts`, `credential/sql.ts`

**Nasıl çalışıyor**
- Yerel SQLite (WAL). Olaylar yayımlanır, `projector.ts` tablolara yansıtır.
- Veritabanı dosyası yalnızca sahibine açık izinle (`0600`) oluşturulur; şifreleme görmedim.
- Kimlik bilgileri `credential` tablosunda JSON olarak tutuluyor; işletim sistemi anahtar zinciri kullanımı bulamadım.
- Dosya anlık görüntüsü ve geri alma git ağaçlarına dayanıyor.

**Bizim için:** Anahtar `keyring`'de, geçmiş şifreli. Kullanıcıda git olmayacağı için anlık görüntü kendi dosya kopyalarımızla yapılır.

**Karşılığı:** `crates/core` (geçmiş, geri alma), `crates/evren-client` (anahtar) · Faz 1

## 7. Sağlayıcı katmanı

**Dosyalar:** `packages/ai/src/protocols/openai-chat.ts`, `protocols/openai-compatible-chat.ts`, `protocols/anthropic-messages.ts`, `providers/`, `route/client.ts`, `route/executor.ts`, `route/framing.ts`, `route/transport/`; çekirdek tarafı `packages/core/src/provider.ts`, `model-resolver.ts`, `plugin/provider/`

**Nasıl çalışıyor**
- Protokol (istek/akış biçimi), rota (adres, kimlik, taşıma) ve sağlayıcı ayrı katmanlar.
- Onlarca sağlayıcı; model kataloğu models.dev kaynağından.
- `openai-chat.ts` hem `reasoning` hem `reasoning_content` alanını okuyor.

**Karşılığı:** `crates/evren-client` · Faz 1 (yalnızca EVREN, chat completions); çoklu sağlayıcı · Faz 5

## 8. Arayüz

| Paket | Ne | Teknoloji |
|---|---|---|
| `packages/tui` | Terminal arayüzü | SolidJS + OpenTUI |
| `packages/app` | Web arayüzü | SolidJS |
| `packages/desktop` | Masaüstü kabuğu (`src/main`, `preload`, `renderer`) | Electron |
| `packages/session-ui`, `packages/ui` | Sohbet zaman çizelgesi ve bileşenler | SolidJS |
| `packages/cli` | Komut satırı girişi, sunucu yönetimi | TypeScript |
| `packages/cli-rs` | Yeni CLI/TUI | Rust |
| `packages/server`, `protocol`, `client`, `sdk` | Arayüzlerin konuştuğu HTTP API | TypeScript |

**Bizim için:** Tauri uygulaması çekirdeğe doğrudan bağlanır; yerel HTTP sunucusu açmaya gerek yok. Yararlanılacak yerler: onay pencereleri, zaman çizelgesi ve bağlantı hatası akışları (`packages/app/src/session`, `packages/session-ui/src`).

**Karşılığı:** `app/` · Faz 3 (geçici CLI: `crates/cli` · Faz 1)

## Eşleştirme özeti

| OpenCode parçası | Bizde | Faz |
|---|---|---|
| `core/src/session/runner` | `crates/core` ajan döngüsü | 1 |
| `core/src/tool.ts`, `tool/plugin` | `crates/core` araçlar | 1 |
| `core/src/permission*`, `managed-policy.ts` | `crates/policy` | 1 |
| `ai/src/protocols`, `ai/src/route` | `crates/evren-client` | 1 |
| `core/src/database`, `session/sql.ts`, `snapshot.ts` | `crates/core` geçmiş ve geri alma | 1 |
| (karşılığı yok) | `crates/masking` | 2 |
| `core/src/mcp` | `crates/mcp-office` + istemci | 2 |
| `app`, `desktop`, `session-ui` | `app/` (Tauri) | 3 |
| `core/src/skill*`, `config/plugin/skill*` | `crates/core` + `skills/` | 4 |
| `ai/src/providers`, `core/src/plugin/provider` | `open-providers` feature | 5 |
| `cli/src/services/updater.ts`, `services/update` | Kendi imzalı güncellememiz | 6 |

## Güvenli Modda taşınmayacaklar

| Konu | Dosya yolları |
|---|---|
| Paylaşım (share) | `services/legacy/src/share.ts` (V2'de paylaşım kaldırılmış; eski sunucu) |
| Telemetri (OTLP) | `packages/util/src/observability.ts`, `packages/util/src/observability/otlp.ts`, `packages/cli-rs/crates/cli/src/telemetry.rs` |
| Çökme raporu (Sentry) | `packages/desktop/src/renderer/startup/sentry.ts`, `packages/app/src/entry.tsx` |
| models.dev kataloğu | `packages/core/src/models-dev.ts`, `plugin/models-dev.ts`, `models-dev/` |
| Uygulama güncelleme | `packages/cli/src/services/updater.ts`, `packages/cli/src/commands/handlers/upgrade.ts`, `services/update`, `packages/desktop/package.json` (`electron-updater`) |
| Eklenti güncelleme ve npm kurulumu | `packages/core/src/plugin/update.ts`, `packages/util/src/npm.ts`, `npm-config.ts` |
| "Yenilikler" sorgusu | `packages/gui-plugins/src/updater/whats-new.tsx` |
| Web arama ve getirme | `packages/core/src/plugin/websearch/`, `tool/plugin/websearch.ts`, `tool/plugin/webfetch.ts`, `codemode/fetch.ts` |
| Çalışırken indirme | `packages/core/src/ripgrep/binary.ts`, `packages/tui/src/parsers-config.ts` |
| Uzak skill ve depo çekme | `packages/core/src/skill/discovery.ts`, `repository.ts` |
| Uzak yapılandırma | `packages/core/src/wellknown.ts`, `config/integration.ts` |
| OpenCode hesabı ve barındırılan model | `packages/core/src/console-access.ts`, `account/`, `plugin/provider/opencode.ts`, `packages/ai/src/providers/opencode.ts` |
| Atıf başlıkları | `packages/core/src/plugin/provider/attribution.ts` |
| Uzak MCP ve OAuth | `packages/core/src/mcp/oauth.ts`, `mcp/client.ts` (uzak taşıma) |
| Telefon bildirimi aktarıcıları | `packages/core/src/push/` |
| Uzaktan erişim eşleştirme | `packages/server/src/pairing.ts` |
| Ses, görsel, video üretimi | `packages/core/src/voice.ts`, `video-generation.ts`, `tool/plugin/image-generate.ts`, `video-generate.ts` |
| Bulut hizmetleri | `services/` (site, legacy, data, update, files) |

Bu liste taramaya dayanır, eksiksiz olduğu garanti değildir. Asıl güvence `crates/policy` allowlist'idir: listede olmayan hiçbir adrese istek çıkamaz.
