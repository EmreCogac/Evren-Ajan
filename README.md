# Evren AI Ajan (Gayriresmi)

**Bu proje resmi değildir.** Devletin, SSB'nin ya da EVREN platformunun resmi bir ürünü değildir. Bu kurumlarla resmi bir bağı yoktur ve bağımsız olarak geliştirilmektedir.

## Bu proje ne?

Memurların, müdürlerin ve öğretmenlerin günlük işlerini (Excel tabloları, Word belgeleri, resmi yazılar, tutanaklar, dilekçeler vb.) yapay zekâ yardımıyla yapabilmesi için tasarlanan, **açık kaynaklı ve ücretsiz** bir masaüstü ajanıdır.

Hedef, teknik bilgisi olmayan kullanıcıların da kullanabilmesidir. Bu yüzden kurulum ve hata mesajları sade Türkçedir.

## Şu anki durum

Program yazıldı ve **deneme aşamasındadır**. Henüz yayımlanmış bir sürüm yoktur; kurulum dosyaları imzalı değildir. Testler gerçek EVREN sunucusu yerine sahte bir sunucuyla yapılmıştır; gerçek EVREN anahtarıyla ve teknik olmayan kullanıcılarla deneme henüz yapılmadı. Önemli bir işte güvenmeden önce sonuçları kendin kontrol et.

## Neler yapabiliyor?

- Excel, ODS ve Word dosyalarını okuma, düzenleme ve oluşturma; PDF ve resimden yazı okuma
- Resmi yazı, dilekçe, tutanak, not çizelgesi gibi hazır iş kalıpları
- TC kimlik no, IBAN, telefon ve e-posta gibi kalıbı belli bilgileri modele göndermeden önce gizleme (adlar gibi serbest yazılar kendiliğinden tanınmaz)
- Her değişiklikten önce onay isteme, dosya değişikliklerini geri alma
- Türkçe masaüstü arayüzü ve kurulum sihirbazı
- İsteğe bağlı ekran yardımcısı (yalnızca Windows, kapalı gelir): seçtiğin programın penceresinde onayınla çalışma

Kullanım için bkz. [`docs/KILAVUZ.md`](docs/KILAVUZ.md), BT birimleri için [`docs/BT_KILAVUZU.md`](docs/BT_KILAVUZU.md). Ayrıntılı yol haritası için bkz. [`docs/PLAN.md`](docs/PLAN.md).

## EVREN ile ilişki

Program, varsayılan olarak **EVREN LLM API**'sini yapay zekâ modeli sağlayıcısı olarak kullanır. Bu bir kullanım ilişkisidir: proje EVREN'in bir parçası değildir ve EVREN tarafından işletilmez.

EVREN'i kullanmak için EVREN'in kendi kullanım şartlarını kabul etmek ve kendi API anahtarını almak gerekir. Bu proje şartları kullanıcı adına kabul etmez.

## Güvenlik ve gizlilik ilkeleri

Bir yapay zekâ ajanının yaptığı güvenlik incelemesi [`docs/GUVENLIK_INCELEMESI.md`](docs/GUVENLIK_INCELEMESI.md) dosyasındadır; bir insanın incelemesinin yerini tutmaz. Temel ilkeler:

- **Güvenli Mod varsayılandır.** Bu modda program verileri yalnızca EVREN'e gönderir. Windows'un kendi bileşenleri için bkz. BT kılavuzu 1.1.
- **Ücret, reklam, abonelik ve telemetri yoktur.** Kullanıcıdan hiçbir şey satın alınmaz.
- **Açık kaynak.** Her davranış kaynak kodundan okunabilir olmalıdır.

Verilerin nereye gittiği, nerede saklandığı ve nasıl silineceği [`docs/GIZLILIK.md`](docs/GIZLILIK.md) dosyasında anlatılır.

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
