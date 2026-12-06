# Evren AI Ajan (Gayriresmi)

**Bu proje resmi değildir.** Devletin, SSB'nin ya da EVREN platformunun resmi bir ürünü değildir. Bu kurumlarla resmi bir bağı yoktur ve bağımsız olarak geliştirilmektedir.

## Bu proje ne?

Memurların, müdürlerin ve öğretmenlerin günlük işlerini (Excel tabloları, Word belgeleri, resmi yazılar, tutanaklar, dilekçeler vb.) yapay zekâ yardımıyla yapabilmesi için tasarlanan, **açık kaynaklı ve ücretsiz** bir masaüstü ajanıdır.

Hedef, teknik bilgisi olmayan kullanıcıların da kullanabilmesidir. Bu yüzden kurulum ve hata mesajları sade Türkçe olacak şekilde planlanmaktadır.

## Şu anki durum

Proje henüz **hazırlık aşamasındadır** (Faz 0). Bugün depoda:

- Proje kuralları ve görev listesi (`AGENTS.md`, `docs/PLAN.md`, `docs/TASKS.md`)
- Boş Rust çalışma alanı; crate'ler (`evren-client`, `core`, `policy`, `masking`, `mcp-office`) henüz yalnızca şablon iskeletidir
- OpenCode'un salt okunur referans kopyası (`reference/opencode`)

Bugün çalıştırılabilir bir uygulama **yoktur**. Aşağıdaki özellikler yol haritasında yer alır ve henüz hazır değildir.

## Planlanan özellikler

- Excel ve Word dosyalarını okuma, düzenleme ve oluşturma
- Resmi yazı, dilekçe, tutanak gibi hazır iş kalıpları
- Kişisel verileri (TC kimlik no, IBAN gibi) modele göndermeden önce maskeleme
- Türkçe masaüstü arayüzü ve kurulum sihirbazı

Ayrıntılı yol haritası için bkz. [`docs/PLAN.md`](docs/PLAN.md).

## EVREN ile ilişki

Proje, varsayılan olarak **EVREN LLM API**'sini yapay zekâ modeli sağlayıcısı olarak kullanmayı planlar. Bu bir kullanım ilişkisidir: proje EVREN'in bir parçası değildir ve EVREN tarafından işletilmez.

EVREN'i kullanmak için EVREN'in kendi kullanım şartlarını kabul etmek ve kendi API anahtarını almak gerekir. Bu proje şartları kullanıcı adına kabul etmez.

## Güvenlik ve gizlilik ilkeleri

Bu ilkeler projenin tasarım hedefleridir; kodlama sırasında da bu hedefler esas alınır:

- **Güvenli Mod varsayılandır.** Bu modda veriler yalnızca EVREN'e gönderilir, başka bir yere gönderilmez.
- **Ücret, reklam, abonelik ve telemetri yoktur.** Kullanıcıdan hiçbir şey satın alınmaz.
- **Açık kaynak.** Her davranış kaynak kodundan okunabilir olmalıdır.

## Lisans ve referanslar

- Proje MIT lisansı altındadır. Etkin lisans, depodaki kök [`LICENSE`](LICENSE) dosyasıdır.
- [OpenCode](https://github.com/anomalyco/opencode) (MIT) bir referans olarak incelenmektedir. OpenCode'un kodu kopyalanmaz; davranışı Rust ile yeniden tasarlanır. Referans kopyası `reference/opencode` klasöründe salt okunur olarak tutulur.

Referans klasörünü indirmek için (isteğe bağlı):

```
git submodule update --init --depth 1 reference/opencode
```

## Geliştiriciler için

Çalışma kuralları, görev akışı ve kodlama standartları [`AGENTS.md`](AGENTS.md) dosyasındadır. Görev listesi [`docs/TASKS.md`](docs/TASKS.md) dosyasındadır.

Linux ve Pardus'ta derlemek için `libdbus-1-dev` ve `pkg-config` paketleri gerekir. API anahtarı, yerel D-Bus oturumunda çalışan bir Secret Service anahtar zincirinde saklanır.

Çalışma alanını test etmek için:

```
cargo test
```
