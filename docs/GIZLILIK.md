# Gizlilik beyanı

Bu belge Evren Ajan (gayriresmi) programının hangi bilgileri nereye gönderdiğini, nerede sakladığını ve
nasıl sileceğini anlatır. Bu program resmi bir ürün değildir; bu belge de resmi bir politika değildir. Anlatılanlar
programın bugünkü koduna dayanır; kod değişirse belge de güncellenir. Teknik kurallar için
[BT kılavuzu](BT_KILAVUZU.md) geçerlidir.

## Kısaca

- Program yalnızca **EVREN** adresine bağlanır: `https://evren-llmapi.ssyz.org.tr` (443, HTTPS).
- Bilgisayarındaki içerik yalnızca EVREN'e gider; bu, sen bir istek yaptığında ya da onay verdiğinde olur.
- TC kimlik no, IBAN, telefon ve e-posta gönderilmeden önce gizlenir. Ad, adres ve sağlık bilgisi gizlenmez.
- Telemetri, reklam, ödeme ve çökme raporu gönderimi programda yoktur.

## 1. Ne çıkar, kime, ne zaman?

**Kime:** Yalnızca EVREN; program izin verilen tek ana makineye bağlanır
([`http.rs`](../crates/policy/src/http.rs) satır 19). Kurumsal vekil sunucu tanımlıysa bağlantı önce ona gider.

**Ne (Güvenli Mod; kamu sürümünde Açık Mod yoktur):**

- Yazdığın mesajlar ve sohbetin önceki mesajları (sığdığı kadarıyla her istekte modele gider).
- Ajanın okuduğu dosyaların içeriği. Okuma için onay sorulmaz.
- Araçların sonuçları; hafıza açıksa kullanılan hafıza notları.
- Taranmış PDF sayfası ya da resim: yalnızca sen onaylarsan, resim olarak gider. Maskeleme bunlara uygulanamaz.
- Ekran yardımcısı açıksa, seçtiğin pencerenin okunan metni (aşağıya bak).
- Model listesi, günlük kota ve kullanım şartlarının metni için istekler. Şartları yalnızca sen kabul edersin.

**Ne zaman:** Mesaj gönderdiğinde, bir okuma ya da yazma için onay verdiğinde ya da bir işlemi başlattığında.
Program senin istemediğin bir içeriği kendiliğinden göndermez. Bağlantı HTTPS (TLS) ile yapılır.

**Gizlenenler (maskeleme açıkken; varsayılan budur):** TC kimlik no, IBAN, telefon ve e-posta. Gizleme
yalnızca modele giden kopyada yapılır; ekranda ve dosyada gerçek değer kalır. Maskeleme kapatılırsa bunlar
olduğu gibi gider. Senin eklediğin gizleme listesi program kapanınca silinir; yalnızca sohbet geçmişi açıksa o sohbetteki adlar, sohbetle birlikte şifreli saklanır.

**Gizlenmeyenler:** Adlar, adresler, sağlık bilgisi (tanı, hastalık, ilaç) ve serbest yazılar. Taranmış
sayfalardaki hiçbir bilgi gizlenmez. Gizlenmesini istediğin adları
"Gizlenecekler" listesine ekleyebilirsin; taranmış sayfalarda liste de işe yaramaz.

**Ekran yardımcısı (yalnızca Windows; varsayılan kapalı):**

- Okur: seçtiğin programın düğme, kutu ve liste yazıları ([`uia.rs`](../crates/screen/src/uia.rs)).
- Okumaz: şifre kutularının içini ([`tools/screen.rs`](../crates/core/src/tools/screen.rs) satır 122).
  Ekran görüntüsü almaz; ekran kütüphanesinde görüntü alan kod yoktur.
- Seçilemez: tarayıcılar, parola yöneticileri, sistem ayarları, komut kabukları, uzak masaüstü
  ([`policy/screen.rs`](../crates/policy/src/screen.rs) satır 33).
- Modele giden: okunan yazı. Ad ve sağlık bilgisi gibi serbest yazılar gizlenmez.
- Her okuma, tıklama ve yazma için sana sorulur.

**Windows'un kendi bileşenleri:** WebView2 kendi güncelleme ve tanılama trafiğini gönderebilir; program
çökerse Windows Hata Bildirimi döküm alabilir ya da gönderebilir. Bu programın denetiminde değildir.
Ayarlar için [BT kılavuzu 1.1](BT_KILAVUZU.md).

**EVREN'in kendi şartları:** Kullanım şartları ve EVREN'in verileri ne kadar tuttuğu EVREN'in
sorumluluğundadır; bu depodan bilinmez. Şartların metni kurulum sihirbazında okunabilir.

## 2. Bilgisayarda ne saklanır, nasıl silinir?

Kayıt klasörü: Windows'ta `%LOCALAPPDATA%\evren-ajan`, Linux'ta `~/.local/share/evren-ajan`.

| Ne | Nerede | Şifreli mi | Nasıl silinir |
|---|---|---|---|
| EVREN anahtarı | Windows Kimlik Bilgisi Yöneticisi; Linux'ta GNOME Anahtarlığı veya KWallet | Dosyada değil, kasada | Ayarlar > Anahtar > Anahtarı sil |
| Kurum vekil sunucusunun (proxy) kullanıcı adı ve parolası (yalnızca girersen) | Aynı güvenli kasa | Dosyada değil, kasada | Ayarlar > Vekil sunucu (proxy) |
| Sohbet geçmişi (yalnızca açarsan): konuşma, gizlenen adlar, klasörün yolu | `history\session-<kimlik>.evh` | Evet (XChaCha20-Poly1305); anahtar kasada | Sohbet listesinde satırın silme düğmesi; hepsi için Ayarlar > Gizlilik > Saklanan tüm sohbetleri sil |
| Sohbet listesinde görünen bilgi: başlık (ilk mesajın başı), klasör, zaman | `history\summary-<kimlik>.evs` | Evet; aynı anahtar | Sohbetle birlikte silinir |
| Hafıza notları (yalnızca açarsan) | `memory\memory.evm` | Evet; anahtar kasada | Ayarlar > Hafıza > Tüm kayıtları sil > Hepsini sil (anahtarı da yok eder) |
| Denetim kaydı (`audit.jsonl`) | Kayıt klasörü | Hayır, düz metin | Programda düğme yok; dosyayı elle silebilirsin |
| Ayarlar (`settings.toml`) | Kayıt klasörü | Hayır; açık/kapalı seçimleri, sır yok | Silersen ayarlar varsayılana döner |
| Ekran yardımcısı programları (`screen_programs.toml`) | Kayıt klasörü | Hayır | Ayarlar > Ekran yardımcısı bölümünden kaldır |
| Kendi eklediğin hazır işler | `skills\<ad>\SKILL.md` | Hayır | Ayarlar > Hazır işler > Kaldır |
| Pencere bileşeninin (WebView2) kendi dosyaları | Windows'ta `%LOCALAPPDATA%\app.evrenajan.desktop` | Hayır; sayfa gizli modda açılır, sohbet için kullanılmaz | Program kapalıyken klasörü sil |
| Yönetici ayarları (`policy.toml`) | Windows `C:\ProgramData\evren-ajan`; Linux `/etc/evren-ajan` | Hayır | Bilgi işlem birimi |

**Denetim kaydına** zaman, araç adı, hedef ve sonuç yazılır. Hedef dosyanın yolu ya da bir adresin yalnızca
sunucu kısmıdır; içerik, parola ve anahtar yazılmaz. Dosya yolu düz metin olduğu için dosya adları görünür.

**Yalnızca bellekte, diske yazılmaz:** geri alma kopyaları, gizleme listesi (saklanan sohbetlerdeki adlar dışında) ve kaydetmediğin sohbet.
Program kapanınca hepsi gider. Tam temizlik için: anahtarı, hafızayı ve kayıtlı sohbetleri sil, sonra
kayıt klasörünü sil. Windows'ta Kimlik Bilgisi Yöneticisi'nde kalan `evren-ajan` girdilerini de sil.

## 3. Kaldırdıktan sonra ne kalır?

- **Windows (MSI):** Program klasörü, kısayollar ve kayıt defteri girdisi gider. Kalır: kayıt klasörü,
  `%LOCALAPPDATA%\app.evrenajan.desktop`,
  `C:\ProgramData\evren-ajan` ve Kimlik Bilgisi Yöneticisi'ndeki anahtar.
- **Pardus / Debian (.deb):** `apt-get remove` program dosyalarını kaldırır; kayıt klasörü ve anahtar kalır.
  `purge` belgeleri de siler; `/etc/evren-ajan` yine kalır.

Ayrıntı: [BT kılavuzu 8](BT_KILAVUZU.md).
