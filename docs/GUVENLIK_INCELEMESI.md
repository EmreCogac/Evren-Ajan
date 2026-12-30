# Güvenlik incelemesi

Bu incelemeyi bir yapay zekâ ajanı (claude-code/sonnet-5.6) yaptı. **Bir insanın yapacağı güvenlik
incelemesinin yerini tutmaz.** Ajan bu kodu yazmadı; yine de atladığı açıklar olabilir.

- Tarih: 2026-12-30 · İncelenen: `task/phase2-integration`, `31e96d7`
- Kapsanan kapanış görevleri: T2.20, T3.19, T4.12, T5.9, T6.12, T7.8
- Yöntem: kod okuma, `cargo tree`, `cargo audit --no-fetch` ve `cargo deny --offline check`.
  Hiçbir şey derlenmedi, test çalıştırılmadı, program açılmadı.

## Sonuç

**Sonraki durum (2026-12-30):** Aşağıdaki "İkinci inceleme" bölümü bu bölümü düzeltir: formül
açığı ilk düzeltmeyle tam kapanmamıştı.

Bulgu 1, 2 ve 3 bu incelemeden sonra düzeltildi, 4 BT kılavuzuna
yazıldı. Düzeltmeler testlidir, ama bağımsız olarak yeniden incelenmedi. Aşağıdaki metin ve satır
numaraları incelenen sürüme aittir.

Ciddi (yüksek veya kritik) bir açık bulunmadı. İki orta, iki düşük bulgu ve birkaç not var.
Onaysız yazma, silme, komut veya ekran eylemi yolu bulunmadı. Güvenli Modda uygulamanın kendi
kodundan EVREN dışında bir sunucuya bağlanan yol bulunmadı. `unsafe` kod yok.

## Ağ bağlantıları

| Yer | Politikadan geçiyor mu | Not |
|---|---|---|
| EVREN istemcisi (`crates/policy/src/http.rs:158`, `:286`) | Evet | Yalnızca HTTPS, tek adres (`:19`), 443; sistem vekili kapalı |
| Yönlendirme (`crates/policy/src/http.rs:299`) | Evet | Yalnızca aynı köken |
| Test taşıyıcısı (`crates/evren-client/src/transport.rs:142`) | Hayır | Yalnızca test derlemesinde var |
| Açık Mod sağlayıcısı (`crates/policy/src/http/open.rs:223`) | Evet | Ayrı derleme özelliği; yönlendirme yok, yalnızca genel adres |
| Bağlantı açma (`app/src-tauri/src/bridge/links.rs:21`, `host.rs:161`) | Kısmen | Sistem tarayıcısı açılır; `http/https`, kullanıcı onayı sayfada |
| Pencere içeriği (`app/src-tauri/tauri.conf.json:23`) | - | CSP yalnızca IPC'ye izin verir |
| Gezinme, yeni pencere, indirme (`app/src-tauri/src/lib.rs:411`) | - | Uygulama dışı her şey reddedilir |
| Alt süreçler (`crates/child/src/runner.rs:41`) | - | Yalnızca programın kendisi, boş ortam, kabuk yok |
| WebView2 çalışma ortamı | Hayır | Windows bileşeni; bkz. bulgu 4 |

## Araçlar

Onay düzeyi kayıt sırasında sabitlenir. Onay isteği önce denetim kaydına yazılır; yazılamazsa
işlem yapılmaz (`crates/core/src/registry.rs:273`). Kayıtta zaman, araç, hedef ve sonuç vardır,
içerik yoktur (`crates/policy/src/audit.rs:224`). Aşağıdaki araçların hepsi kayda yazar.
Kayıt yerleri: `crates/core/src/session.rs:277`; başlıklar: `:210`; ofis düzeyleri:
`crates/core/src/mcp.rs:38`.

| Araç | Başlık | Düzey |
|---|---|---|
| list_files / read_file | Klasör listeleme / Dosya okuma | Okuma (otomatik) |
| write_file / edit_file | Dosya yazma / Dosya düzenleme | Yazma (onay) |
| ocr | Resimden yazı okuma | Komut (onay) |
| skill | İş kalıbı yükleme | Okuma |
| table_read / word_read / pdf_read | Çizelge / Word belgesi / PDF okuma | Okuma |
| table_write_cells, table_add_column, table_format | Hücre yazma, sütun, biçim | Yazma |
| table_add_sheet, table_rename_sheet, table_create | Sayfa ekleme, ad, yeni çizelge | Yazma |
| table_delete_sheet | Sayfa silme | Silme (onay) |
| word_create / word_edit | Word belgesi oluşturma / düzenleme | Yazma |
| screen_read | Pencere okuma | Komut (onay) |
| screen_act | Pencerede tıklama ve yazma | Komut (onay) |
| read_memory / search_memory | Hafıza okuma / Hafızada arama | Okuma |
| save_memory / replace_memory | Hafızaya kaydetme / kaydı değiştirme | Yazma |
| delete_memory | Hafıza kaydını silme | Silme |

Dosya, pencere, iş kalıbı veya hafıza içeriğine gizlenmiş bir talimat en fazla bir onay sorusu
çıkarabilir ya da modele çalışma klasöründen başka dosya okutabilir (not 6).

## Bulgular

### 1. Orta — Gizlenecekler listesi iş kalıbı kataloğuna uygulanmıyor

- Yer: `crates/core/src/skills/tool.rs:149`, `crates/core/src/masked.rs:306`
- Yol: Kullanıcı bir adı "Gizlenecekler" listesine ekler. Kendi iş kalıbının açıklamasında aynı ad
  geçer. Katalog yalnızca hazır kalıplarla (TC no, IBAN vb.) denetlenir; araç tanımları maskeleme
  katmanından olduğu gibi geçer. Ad, her istekte açık olarak sağlayıcıya gider.
- Öneri: Listenin değiştireceği açıklama ve adları `PRIVATE_DESCRIPTION` ile değiştirin veya
  dışarıda bırakın; sohbet boyunca katalog aynı baytlarda kalsın.
- **Durum: düzeltildi.** Katalog her istekte gizleme listesinden geçiyor (`skills/tool.rs`).

### 2. Orta — write_file her uzantıyı kabul ediyor

- Yer: `crates/core/src/tools/write.rs:280` (uzantı denetimi yok)
- Yol: Bir belgedeki gizli talimat, modele `.bat`, `.hta`, `.vbs`, `.lnk` benzeri bir dosya veya
  `=` ile başlayan hücreli bir `.csv` yazdırmak ister. Kullanıcı içeriği gösteren soruyu onaylar
  ve dosyaya çift tıklar. Dosya, Evren'in denetimi dışında çalışır veya dışarı veri gönderir.
  Excel araçlarındaki formül izin listesi (`crates/mcp-office/src/excel/formula.rs:169`) burada
  yoktur. Teknik olmayan kullanıcı içeriği değerlendiremeyebilir.
- Öneri: Çalıştırılabilir ve betik uzantılarını reddedin; CSV'de `= + - @` ile başlayan hücreleri
  reddedin veya onay sorusunda açıkça uyarın.
- **Durum: düzeltildi.** Yalnızca düz metin türleri yazılıyor; CSV/TSV'de formül reddediliyor
  (`crates/core/src/tools/plain_text.rs`).

### 3. Düşük — Ekran eyleminde pencerenin geri kalanı karşılaştırılmıyor

- Yer: `crates/screen/src/act.rs:256`, `crates/screen/src/lib.rs:230`
- Yol: Onay sorusu açıkken uygulama başlığı değiştirmeden başka bir kayda geçer. Pencere, süreç,
  başlık ve düğme aynı görünür; onaylanan tıklama yeni kayda uygulanır.
- Öneri: Okuma ile eylem arasında penceredeki metinlerin özetini de karşılaştırın.
- **Durum: düzeltildi.** Kutu, liste ve tablo içeriği değiştiyse eylem yapılmıyor. Düz yazı olarak
  gösterilen bir farkı yakalamaz (`crates/screen/src/act.rs`, `record_digest`).

### 4. Düşük — WebView2 ve işletim sistemi davranışı programın elinde değil

- WebView2'nin kendi güncelleme, tanılama ve çökme raporlama trafiği koddan denetlenmiyor ve
  doğrulanmadı. Windows çökme dökümleri sohbet metni içerebilir.
- Öneri: BT kılavuzunda yazın; kurum ilkesiyle (GPO, güvenlik duvarı) kapatılıp ölçülsün.
- **Durum: BT kılavuzu 1.1'e yazıldı.** Gerçek trafik ölçülmedi.

## Notlar (bilerek yapılmış veya sertleştirme)

5. `link_open` ve `approval_answer` sayfaya güvenir (`app/src-tauri/src/lib.rs:277`). Sıkı CSP
   olduğu için sorun görülmedi; ikinci bir savunma katmanı yoktur.
6. Okuma araçları otomatik çalışır: gizli bir talimat, çalışma klasöründeki başka dosyaları
   okutup modele gönderebilir.
7. Maskeleme TC no, IBAN, telefon, e-posta ve kullanıcının listesini kapsar. Ad, adres, parola,
   dosyadaki API anahtarı ve resimler açık gider. Denetim kaydı düz metindir ve dosya adı içerir.
8. (İlk iki eksik giderildi: `forbid(unsafe_code)` eklendi, `cargo-audit` sürümü sabitlendi.) `core`, `evren-client`, `masking`, `mcp-office`, `providers`, `cli` crate'lerinde
   `forbid(unsafe_code)` yok. CI'da `cargo-audit` sürümü sabit değil
   (`.github/workflows/ci.yml:77`, `:177`) ve `pull_request` tetikleyicisi yok. Kurulum dosyaları
   imzasız. Dosya ayrıştırıcı süreç bellek ve süre sınırlı, ama işletim sistemi kum havuzu yok.
   Açık Mod'da vekil sunucu arkasında "yalnızca genel adres" denetimi etkisiz. Yasaklı program
   tanıma ad ve klasöre dayanır.

## Bakıldı, sorun bulunmadı

- Şartlar yalnızca açık kabul ile onaylanır (`crates/evren-client/src/terms.rs:199`; komut
  satırında `ONAYLIYORUM`, `crates/cli/src/login.rs:21`). e-Devlet verisi işlenmiyor. Telemetri
  yok. Program adı "gayriresmi" diye geçiyor; resmi izlenimi veren metin görülmedi.
- Güvenli Mod varsayılan (`crates/policy/src/config.rs:61`). Yönetici dosyası bozuksa kilitli
  kalır. Yayın iş akışı ve denetim betikleri Açık Mod'un yayın derlemesine girmediğini sınıyor.
- Sağlayıcıya geçiş yeni sohbet açar, OCR, ekran ve hafızayı kaldırır
  (`crates/core/src/session/open.rs:34`); taraf değiştiyse mesaj reddedilir
  (`app/src-tauri/src/bridge/chat.rs:640`). Veri karışması yolu bulunmadı.
- Anahtarlar işletim sistemi anahtar zincirinde; sohbet ve hafıza şifreli; kütüphaneler log
  yazmıyor.
- Yazma araçları sorudan sonra dosya değiştiyse reddeder (`crates/core/src/tools/write.rs:254`).
  Onay penceresinde varsayılan "Hayır" (`app/src/approval/approval.ts:121`).
- `cargo audit` (yerel, eski olabilir veri tabanı) ve `cargo deny` temiz. İş akışlarında izinler
  dar, eylemler SHA ile sabit, gizli anahtar yok.

## Doğrulanamayanlar (gerçek anahtar veya makine gerekir)

- Gerçek EVREN geçidinin yönlendirme, şartlar, hata kodu ve saklama davranışı.
- Uygulama ve WebView2'nin gerçek ağ trafiği; kurum vekili ve sertifikası.
- Ekran yardımcısının gerçek Windows programları ve UAC ile davranışı.
- Kurulumun gerçek Windows ve Pardus'ta davranışı; anahtar zinciri.
- Yazılan dosyaların Excel ve LibreOffice'te davranışı. `npm audit` (ağ gerektirir).
- İncelenen sürümün CI sonucu inceleme sırasında henüz tamamlanmamıştı.

## İkinci inceleme (2026-12-30)

İkinci bir yapay zekâ ajanı kodu yalnızca **okuyarak** inceledi; hiçbir şey çalıştırılmadı. Bulgular
aşağıda düzeltildi (T6.15). Düzeltmeler testlidir, ama yeniden incelenmedi. Bu da bir insan
incelemesinin yerini tutmaz.

| Bulgu | Düzey | Yapılan |
|---|---|---|
| `edit_file` var olan bir CSV/TSV formülünü uzatabiliyordu | Orta | İlk formülden satır sonuna kadar her değişiklik reddediliyor. Virgülde kesilen `-5,5+…(` de formül sayılıyor |
| Eski sohbet yalnızca açılınca "adları yeniden ekle" uyarısını yitiriyordu | Orta | Kullanıcı ad ekleyene kadar dosya eski biçimde kalır; yalnızca açmak dosyayı yazmaz |
| Gizlenen ad, tireli iş kalıbı adından görünüyordu | Düşük | Ad listede sunulmuyor; iki harf ya da rakam arasındaki tire boşluk gibi eşleşiyor |
| Maskeli sohbet, maskeleme kapalıyken açılınca açık gidiyordu | Düşük | Sohbet maskeli olduğunu saklar ve maskeli kalır; işareti olmayan dosya maskeli sayılır |
| Sohbet açılırken "tekrar dene" ya da klasör değiştirme yanlış sohbete yol açıyordu | Düşük | Tekrar deneme bekletiliyor; klasör değişince bekleyen açma atılıyor |
| Vekil ya da süzgeçten gelen 403/404, seçili modeli sildiriyordu | Düşük | Yalnızca model güncel listede yoksa bırakılıyor. Seçim kaydedilemese de kayıp model kullanılmıyor |
| XML, denetimin okumadığı bir kodlama bildirebiliyordu | Düşük | UTF-8 ve windows-1254 dışındaki `encoding` reddediliyor |

İlk incelemede "formül reddediliyor" (bulgu 2) denmesi eksikti: yeni içerik denetleniyordu, ama var
olan formül uzatılabiliyordu. Formül denetimi bir tablo programının her ayırıcı ve dil ayarını
bilemez; çözülmüş değil, daraltılmış sayılmalıdır.

Açık kalanlar:

- Ekran yardımcısı, kayıtta yalnızca tırnaksız, salt okunur bir yazı değiştiyse yine eylem yapar.
- Gerçek pencereli testler (`screen_window.rs`, `tests/windows.rs`) derlenir ama CI çalıştırmaz.
- Sohbet açmak, o sohbetin adlarını tüm sohbetlerin paylaştığı tek gizleme listesine ekler.
