# Evren Ajan — BT Birimleri için Kurulum ve Yönetim Kılavuzu

Bu kılavuz kurumların bilgi işlem (BT) birimleri içindir. Evren Ajan **resmi bir ürün değildir**;
devletin, SSB'nin ya da EVREN platformunun ürünü değildir. Açık kaynaklı (MIT), ücretsiz ve
gayriresmi bir masaüstü aracıdır. Ücret, abonelik, reklam, telemetri ve otomatik güncelleme yoktur.

Program iki parçadır: arayüz (`evren-ajan-app`, Windows'ta `evren-ajan-app.exe`) ve komut satırı
aracı (`evren-ajan`). Bu kılavuzda geçen `<sürüm>` yerine indirdiğiniz sürüm numarasını yazın
(örneğin `0.1.0`).

## 1. Veri nereye gider?

- Programın ağ üzerinden bağlandığı **tek adres** `https://evren-llmapi.ssyz.org.tr` adresidir;
  bağlantı **443** portuna HTTPS (TLS) ile yapılır. API yolu `/v1` ile başlar.
- Ana makine adı tam olarak bu olmalıdır; alt alan adları, başka portlar, `http://` ve adreste
  kullanıcı adı/parola kabul edilmez. Yönlendirmeler yalnızca aynı adrese ve en fazla 10 adımda
  izlenir; başka adrese yönlendirme durdurulur.
- Tüm HTTP istekleri `evren-policy` crate'indeki tek istemciden geçer. Sertifika doğrulaması her
  zaman açıktır; sistem veya ortam değişkeni proxy'leri kullanılmaz. Proxy yalnızca `policy.toml`
  içindeki `[network]` ayarıyla tanımlanır.
- Kullanıcı mesajları, modele gönderilen dosya içerikleri ve araç sonuçları bu adrese gider.
  Program izin verilmeyen adreslere bağlantı kurmaz. Anahtar kullanıcının kendi EVREN anahtarıdır;
  kullanım şartlarını kullanıcı kendisi onaylar, program onun adına kabul etmez.

### 1.1 Programın denetlemediği Windows davranışları

Yukarıdaki sınırlar programın kendi kodu içindir. Aşağıdakiler Windows'un bir parçasıdır; program
bunları denetlemez, gerçek ağ trafiği de ölçülmemiştir.

- **WebView2:** Arayüzü Microsoft Edge WebView2 Runtime gösterir. Kendi güncelleme ve tanılama
  trafiği vardır. Tanılama onayı Windows'un "Tanılama verileri" ayarına bağlıdır; Microsoft'a göre
  "gerekli" veriler bu ayardan bağımsız toplanır
  ([açıklama](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy)).
- **Çökme dökümleri:** Program çökerse Windows Hata Bildirimi bellek dökümü alabilir veya
  gönderebilir. Döküm sohbet metni ve dosya içeriği taşıyabilir.

Grup ilkesiyle yapılabilecekler:

| Amaç | İlke veya kayıt defteri değeri |
|---|---|
| WebView2 güncellemesi | `Administrative Templates > Microsoft Edge Update > Microsoft Edge WebView2 Runtime > Update policy override`; `HKLM\SOFTWARE\Policies\Microsoft\EdgeUpdate`, `Update{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` (REG_DWORD; `0` güncelleme kapalı) |
| Tanılama verisi | `Windows Components > Data Collection and Preview Builds > Allow Diagnostic Data` (kapatma seçeneği yalnızca Enterprise, Education ve Server sürümlerinde geçerlidir) |
| Hata bildirimi | `HKLM\Software\Microsoft\Windows\Windows Error Reporting`, `Disabled` (REG_DWORD; `1` kapalı) |
| Yerel döküm dosyası | `HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps` anahtarını tanımlamayın; bu özellik başta kapalıdır. Açıksa hata bildirimi kapalı olsa da döküm yazılabilir |

WebView2 güncellemesini kapatmak güvenlik düzeltmelerini de durdurur; önermiyoruz. Trafiği kurum
güvenlik duvarında ölçüp kararınızı ona göre verin. Kaynaklar:
[Edge Update ilkeleri](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-update-policies),
[Diagnostic Data ilkesi](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-system#allowtelemetry),
[WER ayarları](https://learn.microsoft.com/en-us/windows/win32/wer/wer-settings),
[yerel dökümler](https://learn.microsoft.com/en-us/windows/win32/wer/collecting-user-mode-dumps).

## 2. Kurulum

### 2.1 Windows (MSI)

Kurulum paketi `evren-ajan-gayriresmi_<sürüm>_x64.msi` dosyasıdır. Makine geneli kurulur
(`perMachine`), yönetici yetkisi gerekir. Kurulum yönetici Komut İstemi'nde veya PowerShell'de
şöyle yapılır:

```powershell
msiexec.exe /i "evren-ajan-gayriresmi_<sürüm>_x64.msi" /qn /norestart /l*v "C:\evren-ajan-kurulum.log"
```

- `/qn` sessiz kurulumdur; `/l*v` günlük dosyası yazar. Çıkış kodu `0` başarıdır; diğer kodlarda
  günlük dosyasına bakın.
- Güncelleme: yeni sürümün MSI dosyası aynı `/i` komutuyla kurulur. **Daha küçük sürüm numarası
  reddedilir** (çıkış kodu `1603`), kurulu sürüm çalışmaya devam eder. Onarım: `msiexec.exe /fa`.
- **Aynı sürüm numaralı başka bir derleme**, eskisi kaldırılmadan `/i` ile kurulabilir: dosyalar
  yeni derlemenin olur, listede tek kayıt kalır. Windows bu derlemelerden hangisinin yeni olduğunu
  bilemez; en son kurulan kalır (eskisine de aynı yolla dönülür). Dağıtmadan önce dosyayı
  `SHA256SUMS` ile doğrulayın.
- **Uygulama açıkken sessiz kurulum:** otomatik testte, kurulumu aynı oturumdan çalıştırınca
  Windows (Restart Manager) uygulamayı kapattı, çıkış kodu `0` oldu ve yeniden başlatma
  gerekmedi. Kullanıcının yarım kalan işi kaybolabilir; dağıtımdan önce uygulamayı kapattırın.
  Uzaktan dağıtımda (SYSTEM hesabı, başka oturum) bu durum denenmedi; `3010` dönerse bilgisayarı
  yeniden başlatın.
- Kaldırma: `msiexec.exe /x "evren-ajan-gayriresmi_<sürüm>_x64.msi" /qn /norestart` veya
  program klasöründeki "Evren Ajan (gayriresmi) kaldır" kısayolu (Başlat menüsünde değildir).
- Kurulan dosyalar `C:\Program Files\Evren Ajan (gayriresmi)` klasöründedir: `evren-ajan-app.exe`,
  `evren-ajan.exe`, `LICENSE.txt`, `NOTICE.txt`, `THIRD-PARTY-LICENSES.txt`.
- Kısayollar: Başlat menüsünde
  `%ProgramData%\Microsoft\Windows\Start Menu\Programs\Evren Ajan (gayriresmi)\Evren Ajan (gayriresmi).lnk`,
  masaüstünde `%PUBLIC%\Desktop\Evren Ajan (gayriresmi).lnk`.
- Kurulum sonrası `evren-ajan.exe --version` çıktısı `evren-ajan <sürüm>` olur. Program Visual C++
  yeniden dağıtım paketi istemez.
- MSI hiçbir şey indirmez, WebView2 kurmaz ve `C:\ProgramData\evren-ajan` klasörüne dokunmaz.
  Güncelleme, onarım ve kaldırma sırasında bu klasördeki `policy.toml` yerinde kalır.
- Dosyalar henüz kod imzalı değildir (imzalama çalışması ayrı görevdedir); Windows SmartScreen
  uyarı gösterebilir.

**WebView2:** Windows 11'de Microsoft Edge WebView2 Runtime hazır gelir. Eksikse uygulama açılmaz
ve şu iletiyi gösterip kapanır:

```text
Evren Ajan açılamadı.

Büyük olasılıkla bu bilgisayarda "Microsoft Edge WebView2 Runtime" eksik ya da bozuk.

Bilgi işlem (BT) biriminden bunu kurmasını iste, sonra uygulamayı yeniden aç.
```

MSI WebView2'yi indirmediği için eksikse Microsoft'un çevrimdışı kurucusu önceden kurulmalıdır:
<https://developer.microsoft.com/microsoft-edge/webview2/>. WebView2 kurulu olmayan makinede
uygulama denenmemiştir.

### 2.2 Pardus / Debian (.deb)

Paket `evren-ajan-gayriresmi_<sürüm>_amd64.deb` dosyasıdır; paket adı
`evren-ajan-gayriresmi`dir. Pardus 23 / 25 ve Debian 12 / 13 hedeflenir; Pardus 21'de
`webkit2gtk-4.1` bulunmadığı için çalışmaz. Sessiz kurulum için `dpkg` yerine bağımlılıkları
çözen `apt-get` kullanın:

```bash
sudo apt-get install --yes ./evren-ajan-gayriresmi_<sürüm>_amd64.deb
```

- Güncelleme: yeni `.deb` dosyasıyla aynı komut. Yeniden kurma: aynı komuta `--reinstall` ekleyin.
- Kaldırma: `sudo apt-get remove --yes evren-ajan-gayriresmi`; belgeleri de silmek için
  `sudo apt-get purge --yes evren-ajan-gayriresmi`.
- Bağımlılık `libdbus-1-3`'tür; `gnome-keyring` önerilir. Anahtarın ve şifreli kayıtların
  saklanması için çalışan bir Secret Service gerekir (`gnome-keyring` ya da KWallet). Bunu
  atlamak için `--no-install-recommends` kullanmayın. Arayüz için WebKitGTK 4.1
  (`libwebkit2gtk-4.1-0`) gerekir; eksikse uygulama şu iletiyi gösterip kapanır:

```text
Evren Ajan açılamadı.

Büyük olasılıkla bu bilgisayarda "WebKitGTK 4.1" (Pardus ve Debian'da libwebkit2gtk-4.1-0 paketi) eksik ya da bozuk.

Bilgi işlem (BT) biriminden bunu kurmasını iste, sonra uygulamayı yeniden aç.
```

- Kurulan dosyalar: `/usr/bin/evren-ajan-app`, `/usr/bin/evren-ajan`,
  `/usr/share/applications/Evren Ajan (gayriresmi).desktop`,
  `/usr/share/doc/evren-ajan-gayriresmi/` altında `copyright`, `NOTICE.txt`,
  `THIRD-PARTY-LICENSES.txt` ve `/usr/share/icons/hicolor/.../apps/evren-ajan-app.png`.
- Paket `/etc/evren-ajan` klasörüne sahip değildir ve onu oluşturmaz. Güncelleme, yeniden kurma,
  kaldırma ve `purge` sırasında `/etc/evren-ajan/policy.toml` yerinde kalır.

## 3. Kurulum dosyalarını doğrulama (`SHA256SUMS`)

Sürümde `SHA256SUMS` dosyası ve tüm kurulum dosyaları bulunur. Linux'ta dosyaların bulunduğu
klasörde:

```bash
sha256sum --check --strict SHA256SUMS
```

Windows'ta PowerShell ile bir dosyanın özetini listedeki değerle karşılaştırma:

```powershell
$satir = Select-String -Path .\SHA256SUMS -Pattern '  evren-ajan-gayriresmi_<sürüm>_x64.msi$'
$beklenen = $satir.Line.Substring(0, 64)
$gercek = (Get-FileHash .\evren-ajan-gayriresmi_<sürüm>_x64.msi -Algorithm SHA256).Hash.ToLower()
if ($gercek -eq $beklenen) { 'Tamam' } else { 'UYUSMUYOR' }
```

Özetler eşleşmiyorsa dosyayı kurmayın; dosyayı yeniden indirin ve sürüm sayfasındaki özetlerle
karşılaştırın.

## 4. `policy.toml`: yer, sahip ve izinler

Yönetici ayarları tek bir dosyadan okunur:

- Windows: `C:\ProgramData\evren-ajan\policy.toml`
- Linux: `/etc/evren-ajan/policy.toml`

Paketler bu klasöre ve dosyaya sahip değildir; siz oluşturursunuz. Dosya **UTF-8** olmalıdır
(Notepad'in eklediği bayt sırası işareti kabul edilir), en fazla **64 KiB** olabilir ve normal bir
dosya olmalıdır (klasör, kısayol, bağlantı olamaz). Bilinmeyen bir ayar adı veya geçersiz bir değer
dosyanın tamamını geçersiz kılar.

Bu dosya ağ ayarlarını da belirlediği için program onu yalnızca **güvenilir bir yöneticinin
koyduğu kanıtlanırsa** kullanır. Yolun her seviyesi ve dosya şu kuralları sağlamalıdır:

**Windows**

- Yol yalnızca `C:\...` biçiminde düz yerel disk yolu olmalıdır; UNC (`\\sunucu\...`), aygıt
  (`\\.\`, `\\?\`), sürücüye göreli, 8.3 kısa ad (`PROGRA~1`), `.`/`..`, çift ayırıcı, `:` veri
  akışı, aygıt adları (`CON`, `NUL` vb.) ve sonda nokta/boşluk reddedilir. Her seviye gerçek klasör
  veya dosya olmalıdır; sembolik bağlantı, kavşak (junction) veya başka yeniden ayrıştırma noktası
  reddedilir.
- Her seviyenin (sürücü kökü, `C:\ProgramData`, `C:\ProgramData\evren-ajan` ve dosya) sahibi
  yalnızca şu hesaplardan biri olmalıdır: **SYSTEM**, **Administrators** (`S-1-5-32-544`) veya
  **TrustedInstaller**. Başka sahip reddedilir.
- Erişim listesinde bu güvenilir hesaplar dışındaki bir hesaba izin veren (allow) girdi, o seviyeyi
  veya altındaki girdiyi değiştirmeye, silmeye, yeniden adlandırmaya ya da izinlerini değiştirmeye
  yetki veremez. `C:\ProgramData\evren-ajan` klasöründe, alt klasörlerinde ve dosyada ayrıca yazma,
  ekleme, öznitelik yazma, genişletilmiş öznitelik yazma ve alt öğe silme izni de veremez.
  Reddetme (deny) girdileri bir izin girdisini affetmez; listenin güvenli olduğu kanıtlanamazsa
  dosya güvenilmez sayılır.
- Üst seviyeler (`C:\` ve `C:\ProgramData`) stok Windows izinlerini koruyabilir: kullanıcıların
  doğrudan `ProgramData` altına öğe eklemesine izin veren stok girdi sorun değildir, çünkü
  `evren-ajan` klasörünü silemez veya değiştiremezler.

Yönetici olarak açılmış PowerShell'de klasörü oluşturup izinleri sabitleyin, sonra hazırladığınız
dosyayı kopyalayın; SID yazmak dil bağımsızdır:

```powershell
New-Item -ItemType Directory -Force -Path "C:\ProgramData\evren-ajan" | Out-Null
icacls "C:\ProgramData\evren-ajan" /setowner "*S-1-5-32-544"
icacls "C:\ProgramData\evren-ajan" /reset
icacls "C:\ProgramData\evren-ajan" /grant:r "*S-1-5-32-544:(OI)(CI)(F)" "*S-1-5-18:(OI)(CI)(F)" "*S-1-5-32-545:(OI)(CI)(RX)"
icacls "C:\ProgramData\evren-ajan" /inheritance:r
Copy-Item .\policy.toml "C:\ProgramData\evren-ajan\policy.toml"
icacls "C:\ProgramData\evren-ajan\policy.toml" /setowner "*S-1-5-32-544"
icacls "C:\ProgramData\evren-ajan\policy.toml" /reset
icacls "C:\ProgramData\evren-ajan\policy.toml" /grant:r "*S-1-5-32-544:(F)" "*S-1-5-18:(F)" "*S-1-5-32-545:(RX)"
icacls "C:\ProgramData\evren-ajan\policy.toml" /inheritance:r
```

`/reset` satırı, klasörü sizden önce bir kullanıcı oluşturduysa onun kendine verdiği izinleri siler;
atlamayın. Burada `S-1-5-32-544` Administrators, `S-1-5-18` SYSTEM, `S-1-5-32-545` Users'tır; Users yalnızca
okuyabilir. `ca_file` kullanacaksanız aynı klasördeki sertifika dosyasına da aynı izinleri verin.
Klasörü `C:\` dışında bir yere veya ağ sürücüsüne koymayın; program yalnızca bu sabit yolu okur.

**Linux**

- Kökten dosyaya kadar `/`, `/etc`, `/etc/evren-ajan` ve varsa alt klasörlerin ve dosyanın sahibi
  **root (uid 0)** olmalıdır; hiçbiri sembolik bağlantı olamaz.
- Her seviyede grup ve diğer kullanıcıların yazma bitleri kapalı olmalıdır (`stat` izni
  `0o022` bitlerini içermemeli; örneğin `0755` klasör ve `0644`/`0600` dosya uygundur). POSIX ACL
  varsa grup bitleri maskeyi gösterir; adlandırılmış kullanıcı/grup yazma izni bu bitlerle
  sınırlanır.
- Yol düz, mutlak ve UTF-8 olmalıdır; `..` bileşeni reddedilir. `policy.toml` en fazla 64 KiB,
  ek kök sertifika dosyası en fazla 1 MiB olabilir.

```bash
sudo mkdir -p /etc/evren-ajan
sudo cp docs/policy.ornek.toml /etc/evren-ajan/policy.toml
sudo chown root:root /etc/evren-ajan /etc/evren-ajan/policy.toml
sudo chmod 0755 /etc/evren-ajan
sudo chmod 0644 /etc/evren-ajan/policy.toml
# Ek kurumsal kök sertifika (varsa):
sudo cp corp-ca.pem /etc/evren-ajan/corp-ca.pem
sudo chown root:root /etc/evren-ajan/corp-ca.pem
sudo chmod 0644 /etc/evren-ajan/corp-ca.pem
```

Kontrol için `namei -l /etc/evren-ajan/policy.toml` ve
`stat -c '%U %a %n' / /etc /etc/evren-ajan /etc/evren-ajan/policy.toml` kullanın; üst klasörlerden
biri bile başka bir kullanıcıya yazılabilirse dosya reddedilir. Alt klasör kullanırsanız o klasör
ve içindeki dosya için de aynı sahip ve izinleri uygulayın.

### 4.1 Bozuk veya eksik dosyada ne olur?

Dosya yoksa (ve üst seviyeler güvenliyse) yönetici ayarı yok sayılır ve korumalı varsayılanlar
uygulanır; hata gösterilmez. Dosya varsa ama kullanılamıyorsa program **kapalı kalır** (fail
closed): Güvenli Mod kilitlenir, maskeleme açık ve kilitli, hafıza kapalı ve kilitli, ekran
yardımcısı kapalı ve kilitli, sohbet geçmişi kapalı ve kilitli olur ve hiçbir bağlantı kurulmaz (`PolicyHttpClient` istemci
oluşturamaz). Arayüzde ve bağlantı denemesinde aşağıdaki karşılık gelen ileti görünür:

| Durum | Ne zaman | İleti |
|---|---|---|
| `Unreadable` | Okunamıyor, erişim yok, klasör yerine dosya var, 64 KiB'tan büyük veya G/Ç hatası | `Yönetici ayarları okunamadı. Güvenli Mod kilitli. BT birimine bildir.` |
| `Invalid` | TOML sözdizimi hatası, bilinmeyen ayar, yanlış tür/değer, geçersiz `[network]`, geçersiz `screen_programs` yolu, geçersiz UTF-8 | `Yönetici ayarlarının biçimi geçersiz. Güvenli Mod kilitli. BT birimine bildir.` |
| `Untrusted` | Sahip yönetici/root değil, bağlantı/kavşak var, başkası yazabiliyor veya izin listesi kanıtlanamıyor | `Yönetici ayarlarının güvenilir bir yönetici tarafından konulduğu doğrulanamadı. Güvenli Mod kilitli. BT birimine bildir.` |

`[network]` bölümündeki bir hata tüm dosyayı geçersiz kılar; mod kilidi de dahil hiçbir ayar
uygulanmaz ve bağlantı için `Güvenli bağlantı hazırlanamadı. BT birimine bildir.` görülür.
Dosyayı değiştirdikten sonra programı yeniden başlatın: masaüstü uygulaması policy'yi açılışta bir
kez okur; ağ ayarları ve sertifika dosyası her bağlantı istemcisi kurulurken yeniden okunur ve
kontrol edilir.

## 5. Ayarlar

Tam ve yorumlu örnek dosya: [`docs/policy.ornek.toml`](policy.ornek.toml). Aşağıdaki tabloda
her ayarın türü, varsayılanı ve etkisi vardır.

| Ayar | Tür | Varsayılan | Etki |
|---|---|---|---|
| `mode` | metin: `"secure"` veya `"open"` | `"secure"` | `"open"` Açık Mod'a izin verir; yalnızca kullanıcı da açık modu seçerse ve `locked` true değilse etkin olur. Bugünkü kamu derlemesinde Açık Mod yoktur; iki mod da EVREN adresini kullanır. |
| `locked` | mantıksal (`true`/`false`) | `false` | `true` ise Güvenli Mod kilitlenir; `mode` ne olursa olsun ve kullanıcı ne seçerse seçsin etkin mod Güvenli Mod'dur. |
| `masking` | metin: `"on"` veya `"off"` | yok (kullanıcı seçer; açık başlar) | `"on"` maskelemeyi herkes için açar ve kilitler; `"off"` kapatır ve kilitler. Yoksa kullanıcı değiştirebilir; kullanıcı açıkça kapatana kadar açıktır. |
| `memory` | metin: `"off"` veya `"allow"` | `"allow"` | `"off"` kalıcı hafızayı yasaklar ve kilitler. `"allow"` kullanıcıya bırakır; hafıza kullanıcı açıkça açana kadar kapalıdır. Yönetici hafızayı kullanıcı adına açamaz (`"on"` geçersizdir). |
| `history` | metin: `"off"` veya `"allow"` | `"allow"` | `"off"` sohbet geçmişini yasaklar ve kilitler: hiçbir konuşma kaydedilmez, listelenmez, açılmaz; kayıtlı olanları silmek mümkündür. `"allow"` kullanıcıya bırakır; geçmiş kullanıcı açıkça açana kadar kapalıdır. Yönetici geçmişi kullanıcı adına açamaz (`"on"` geçersizdir). |
| `screen` | metin: `"off"` veya `"allow"` | `"allow"` | `"off"` ekran yardımcısını yasaklar ve kilitler. `"allow"` kullanıcıya bırakır; yardımcı kullanıcı açıkça açana kadar kapalıdır. |
| `screen_programs` | metin dizisi (tam `.exe` yolları) | yok | Ekran yardımcısının çalışabileceği programları sınırlar ve bu programların nerede kurulu olduğunu onaylar. Yoksa yalnızca `C:\Program Files` veya `C:\Program Files (x86)` altındaki bir alt klasördeki programlar kullanılabilir. |
| `[network] proxy` | metin | yok (doğrudan bağlantı) | Kurumsal vekil sunucu. Yalnızca `http://host[:port]` veya `https://host[:port]` biçimi kabul edilir. |
| `[network] ca_file` | metin (tam yol) | yok | Ek kök sertifika dosyası (PEM). Yalnızca `C:\ProgramData\evren-ajan` ya da `/etc/evren-ajan` klasörünün **içinde** olabilir. |

Tam örnek (bu bloktaki değerler örnek dosyayla aynıdır; `ca_file` satırları yorumdur, çünkü yol
işletim sistemine göre değişir):

```toml
mode = "secure"
locked = true
masking = "on"
memory = "off"
history = "off"
screen = "off"
screen_programs = ["C:\\Program Files\\KurumUygulamasi\\uygulama.exe"]

[network]
proxy = "http://proxy.kurum.local:3128"
# ca_file = "C:\\ProgramData\\evren-ajan\\corp-ca.pem"
# ca_file = "/etc/evren-ajan/corp-ca.pem"
```

### 5.1 Yönetici kilitleri

- **Maskeleme:** `masking = "on"` (yukarıdaki örnek) maskelemeyi açar ve kilitler; kullanıcı
  kapatamaz, arayüzde "Maskeleme yöneticin tarafından açık tutuluyor." yazar. `masking = "off"`
  kapatır ve kilitler; arayüzde "Maskeleme yöneticin tarafından kapatıldı. Kişisel bilgiler modele
  olduğu gibi gider." yazar (önerilmez). Policy dosyası kullanılamazsa maskeleme açık ve kilitli
  kalır.
- **Hafıza:** `memory = "off"` hafızayı kapatır ve kilitler; arayüzde "Hafıza yöneticin tarafından
  kapatıldı." yazar. `memory = "allow"` kullanıcıya bırakır; hafıza varsayılan kapalıdır. Policy
  dosyası kullanılamazsa hafıza kapalı ve kilitli kalır.
- **Sohbet geçmişi:** `history = "off"` geçmişi kapatır ve kilitler; arayüzde "Sohbet geçmişi
  yöneticin tarafından kapatıldı." yazar. Komut satırındaki `/kaydet` ve `/devam` da reddedilir.
  `history = "allow"` kullanıcıya bırakır; geçmiş varsayılan kapalıdır. Policy dosyası
  kullanılamazsa kapalı ve kilitli kalır.
- **Ekran yardımcısı:** `screen = "off"` yardımcıyı kapatır ve kilitler; arayüzde "Ekran yardımcısı
  yöneticin tarafından kapatıldı." yazar. `screen = "allow"` kullanıcıya bırakır; varsayılan
  kapalıdır. Policy dosyası kullanılamazsa kapalı ve kilitli kalır. Arayüzde Ayarlar > Ekran
  yardımcısı bölümünden açılır; yalnızca Windows'ta kullanılabilir.
- **Program sınırı örneği:** aşağıdaki ayar ekran yardımcısını yalnızca iki programla sınırlar.
  Yol düz, tam, yerel bir `X:\...\.exe` yolu olmalıdır; ağ/aygıt/göreli yollar, `.`/`..`, çift
  ayırıcı, `:` akışı, aygıt adları ve 8.3 kısa adlar reddedilir. Tarayıcılar, parola yöneticileri,
  sistem araçları, kabuklar, uzak masaüstü programları ve Evren Ajan'ın kendi klasörü her durumda
  yasaktır; `C:\Windows` altındakiler de yasaktır. `screen_programs` yazıldığında listede olmayan
  programlar reddedilir.

```toml
screen = "allow"
screen_programs = ["C:\\Program Files\\KurumUygulamasi\\uygulama.exe", "C:\\Program Files\\Baska Kurum\\arac.exe"]
```

### 5.2 Açık mod örneği

`locked = true` yoksa ve `mode = "open"` ise Açık Mod'a izin verilir; kullanıcı açık modu seçmediği
sürece Güvenli Mod etkin kalır.

```toml
mode = "open"
```

**Kamu derlemesinde Açık Mod yoktur:** ek sağlayıcıya bağlanan kod programın içinde bulunmaz, ilgili
ekran gösterilmez ve komutlar her zaman reddedilir; `policy.toml` bunu değiştiremez.

**Açık derlemede** (ayrıca derlenen sürüm) `mode` ve `locked` şunları yapar:

- `mode = "open"` ve `locked` true değil: kullanıcı uyarıyı onaylayıp Açık Mod'a geçebilir ve tek
  bir sağlayıcı (adres, anahtar, model) ekleyebilir. O sırada ağ izni yalnızca bu adrese verilir;
  yerel ya da özel ağa çözülen adresler reddedilir (vekil sunucu kullanılıyorsa adı vekil çözer).
- `locked = true` ya da `mode = "secure"`: Açık Mod'a geçilemez, sağlayıcı eklenemez, sınanamaz ve
  kullanılamaz. Kullanım sırasında kilit gelirse sonraki ileti gönderilmez. Kayıtlı sağlayıcı
  silinebilir.
- Sağlayıcı ayarı kullanıcı klasöründe `provider.toml` dosyasındadır (anahtar içermez). Anahtar
  işletim sisteminin kasasında `evren-provider-key` adlı ayrı bir öğedir. Sağlayıcıyla yapılan
  konuşmalar kaydedilmez, hafıza ve ekran yardımcısı bu konuşmalarda kapalıdır.

## 6. Kurumsal proxy ve kendi kök sertifikanız

Tüm bağlantılar EVREN adresine (443) gider. Proxy kullanıldığında istemci proxy'ye yalnızca
`CONNECT evren-llmapi.ssyz.org.tr:443` tüneli açar; hedef kontrolü proxy'den önce yapılır ve
yalnızca EVREN adresine izin verilir. Proxy yalnızca policy'de yazılıysa kullanılır; ortam
değişkenleri ve Windows sistem proxy'si yok sayılır.

- `proxy` değeri yalnızca `http://host[:port]` veya `https://host[:port]` olabilir; adreste kullanıcı
  adı, parola, yol, sorgu veya parça olamaz (`http://kullanici:parola@vekil:8080` **geçersizdir** ve
  dosyanın tamamını bozar). IPv6 adresleri `[::1]` gibi köşeli parantezle yazılabilir.
- `https://` proxy'ye TLS ile bağlanılır ve proxy sertifikası da doğrulanır; ek kök sertifika
  gerekiyorsa `ca_file` ile verilir.
- Sertifika doğrulamasını kapatacak bir ayar yoktur. `insecure`, `verify`, `tls_verify`,
  `danger_accept_invalid_certs`, `use_env_proxy`, `no_proxy`, `proxy_password` gibi bilinmeyen
  anahtarlar reddedilir ve dosya geçersiz olur.

Proxy kullanıcı adı ve parola istiyorsa kullanıcı bunu bir hata iletisiyle görür (metinler 9.
bölümde). Uygulamada iletinin yanındaki **Proxy bilgilerini gir** düğmesi bir kullanıcı adı ve gizli
parola alanı açar; bilgiler sonradan **Ayarlar → Vekil sunucu (proxy)** altından değiştirilebilir
veya silinebilir. Komut satırında `evren-ajan proxy` kaydeder, `evren-ajan proxy sil` siler. Bilgiler
`policy.toml` veya başka bir dosyaya yazılmaz; yalnızca o kullanıcının güvenli kasasında (Windows'ta
Kimlik Bilgisi Yöneticisi, Linux'ta GNOME Anahtarlığı veya KWallet) durur ve yalnızca `https://`
proxy'ye gönderilir. `http://` proxy'de bilgi sorulmaz, kaydedilmez ve gönderilmez. Bilgileri
kullanıcıya BT birimi vermelidir.

Kendi kök sertifikanızı kullanmak için PEM dosyasını yönetici klasörünün içine, örneğin
`C:\ProgramData\evren-ajan\corp-ca.pem` veya `/etc/evren-ajan/corp-ca.pem` konumuna koyun ve
`policy.toml` içinde açın:

```toml
[network]
proxy = "http://proxy.kurum.local:3128"
# ca_file = "C:\\ProgramData\\evren-ajan\\corp-ca.pem"
# ca_file = "/etc/evren-ajan/corp-ca.pem"
```

- `ca_file` yolu tam ve mutlak olmalıdır; yönetici klasörünün kendisi değil, içindeki bir dosyaya
  işaret etmelidir (alt klasör de olur). Göreli yol, `..`, ağ/aygıt yolu ve başka yerdeki dosya
  reddedilir.
- Dosya her okunduğunda yönetici sahipliği ve izinleri yeniden kontrol edilir; en fazla 1 MiB
  okunur ve PEM paketinde 1 ile 64 arası sertifika bulunmalıdır. Dosya yoksa, bozuksa veya
  güvenilmezse bağlantı kurulmaz:
  `Güvenli bağlantı hazırlanamadı. BT birimine bildir.`
- Ek kök sertifikalar yerleşik köklerin yanına eklenir; doğrulama kapanmaz.

## 7. Kullanıcı verileri, denetim kaydı ve anahtar

Kullanıcıya ait kayıtlar kullanıcı başına şu klasördedir (program bu klasörü gerektiğinde
oluşturur):

- Windows: `%LOCALAPPDATA%\evren-ajan` (yalnızca mutlak `LOCALAPPDATA` kabul edilir).
- Linux: `$XDG_DATA_HOME/evren-ajan`; tanımlı değilse `~/.local/share/evren-ajan`.

Bu klasörde tutulanlar:

- `settings.toml`: kullanıcının maskeleme/hafıza/ekran yardımcısı seçimleri; yalnızca mantıksal
  değerler, sır yoktur. Bozuk, okunamayan veya Unix'te başkalarının yazabildiği dosya "seçim yok"
  sayılır ve her anahtar korumalı varsayılanına döner; dosya değiştirilirken geçici dosya `0600`
  izniyle yazılır. Kilit dosyası `settings.lock`'tur.
- `screen_programs.toml`: kullanıcının ekran yardımcısı için seçtiği programlar (en fazla 50).
- `audit.jsonl`: **denetim kaydı** (aşağıda).
- `history/`: kaydedilen sohbetler (`session-<kimlik>.evh`, şifreli), listede gösterilen kısa
  bilgi (`summary-<kimlik>.evs`, şifreli: başlık, klasör, zaman) ve sırrı olmayan `.key-id`
  dosyası. Yalnızca kullanıcı sohbet geçmişini açarsa (ya da komut satırında `/kaydet` yazarsa)
  yazılır.
- `memory/`: kalıcı hafıza kayıtları (`memory.evm`, şifreli), sırrı olmayan `.memory-key-id` ve
  kilit dosyası `lock` (`.lock`).
- `skills/`: kullanıcının eklediği hazır işler (`<ad>/SKILL.md`).

Hafıza ve sohbet dosyaları düz metin değildir; XChaCha20-Poly1305 ile şifrelenir, şifreleme
anahtarları dosyada değil işletim sisteminin kimlik bilgisi kasasındadır. Kullanıcı klasörü dışına
çıkılmaz; çalışma klasörü bu kayıt klasörünü içeriyorsa program onu çalışma klasörü olarak kabul
etmez.

**Denetim kaydı (`audit.jsonl`)** bu bilgisayarda, eklenir-silinmez (append-only) düz bir JSON
Satırı (JSON Lines) dosyasıdır; satır başına bir kayıt vardır. Kayıt yalnızca şu alanları içerir:

```text
{"v":1,"ts":"2026-01-02T03:04:05Z","tool":"read_file","target":"belgeler/ornek.txt","outcome":"done"}
```

- `v`: biçim sürümü (`1`), `ts`: UTC zaman (`YYYY-MM-DDTHH:MM:SSZ`), `tool`: araç adı (en fazla 64
  bayt; harf, rakam, `_`, `-`, `.`), `target`: hedef (en fazla 1024 bayt; uzunsa karakter sınırında
  kesilir ve `"truncated":true` eklenir), `outcome`: isteğe bağlı sonuç (`requested`, `done`,
  `failed`, `denied`, `unanswered`, `refused`).
- İçerik, dosya metni, araç parametreleri, anahtar veya başka yükler için alan **yoktur**. Hedef URL
  ise yalnızca `şema://sunucu[:port]` kalır; kullanıcı adı, parola, yol, sorgu ve parça kaydedilmez.
  Kontrol karakterleri ve yönlendirme/bidi işaretleri `\uXXXX` olarak kaçırılır.
- Dosya yalnızca bu bilgisayardaki normal bir dosyadır; sembolik bağlantı, Windows yeniden
  ayrıştırma noktası, ağ veya aygıt yolu reddedilir. Unix'te dosya `0600` izniyle oluşturulur;
  Windows'ta kullanıcının kendi `%LOCALAPPDATA%` klasöründedir.
- Her kayıt tek yazımla eklenir ve diske eşitlenir; kilitleme süreç içinde ve süreçler arasında
  yapılır. Bir işlem kaydedilemiyorsa o işlem yapılmaz (kayıtsız işlem çalışmaz). Örnek `tool`
  adları: `accept_terms`, `set_masking`, `set_memory`, `replace_memory`, `delete_memory`,
  `clear_memory`, `set_history`, `open_history`, `screen_on`, `screen_off`, `screen_add`, `screen_remove`, `start_history`,
  `delete_history`, `read_file`, `write_file`.

**EVREN anahtarı ve şifreleme anahtarları** hiçbir dosyaya yazılmaz:

- Windows: Kimlik Bilgisi Yöneticisi, hizmet adı `evren-ajan`, kullanıcı adı `evren-llm-api-key`,
  `Local` kalıcılık (etki alanı profiliyle dolaşmaz).
- Linux: Secret Service (GNOME Anahtarlığı veya KWallet); yalnızca yerel D-Bus oturumuna bağlanır
  (`DBUS_SESSION_BUS_ADDRESS` `unix:path=` veya `unix:abstract=` olmalıdır; bağlantı zaman aşımı 5
  saniyedir). Oturum veriyolu yoksa veya kasa kilitliyse hata verilir; dosya ya da ortam değişkeni
  yedeği yoktur.
- Hafıza ve sohbet şifreleme anahtarları EVREN anahtarından ayrı kimlik bilgisi öğeleridir
  (`evren-history-key-v1.<kimlik>`); her kayıt defterinin kendi anahtarı vardır.

## 8. Programı ve verilerini kaldırma

Programı kaldırmak kullanıcı ayarlarını, denetim kaydını, hafızayı, kayıtlı sohbetleri, anahtarı
ve `policy.toml` dosyasını **silmez**.

- **Windows:** MSI kaldırma (Bölüm 2.1) program klasörünü, kısayolları ve kayıt defteri girdisini
  kaldırır; `C:\ProgramData\evren-ajan` yerinde kalır. Tamamen temizlemek için:
  1. Uygulamada "Ayarlar > Anahtar > Anahtarı sil" ile EVREN anahtarını silin; hafızayı "Tüm
     kayıtları sil", kayıtlı sohbetleri varsa uygulama/araçtaki silme yolu ile kaldırın.
  2. Gerekirse Windows Kimlik Bilgisi Yöneticisi'nde `evren-ajan` hizmetine ait girdileri
     (EVREN anahtarı ve `evren-history-key-v1...` şifreleme anahtarları) silin.
  3. Kullanıcı kayıt klasörünü silin: `%LOCALAPPDATA%\evren-ajan`. WebView2'nin bu program için
     oluşturduğu `%LOCALAPPDATA%\app.evrenajan.desktop` klasörünü de silin.
  4. Yönetici olarak `C:\ProgramData\evren-ajan` klasörünü (policy ve sertifika) silin.
- **Linux:** `sudo apt-get remove --yes evren-ajan-gayriresmi` program dosyalarını, kısayolu,
  simgeyi ve belgeleri kaldırır; `/etc/evren-ajan` yerinde kalır. Tamamen temizlemek için:
  1. Anahtarı uygulamanın ayarlarından silin; hafızayı ve kayıtlı sohbetleri (CLI'da `/sil`)
     silin; gerekirse `gnome-keyring`/KWallet içinde `evren-ajan` hizmetine ait girdileri silin.
  2. Her kullanıcı için `~/.local/share/evren-ajan` klasörünü (veya `$XDG_DATA_HOME/evren-ajan`)
     silin.
  3. `sudo rm -rf /etc/evren-ajan` ile yönetici ayarlarını silin.

Hafıza kayıtlarını "Tüm kayıtları sil" ile silmek kayıtların şifreleme anahtarını da yok eder;
dosyanın eski bir kopyası geri konursa bile yeni anahtarla açılamaz. Başka bir yol kullanan
kopyalar (örneğin sohbet dosyası) yerine konursa program bunu tespit edemez; bu yüzden kasa
girdilerini de silmek önemlidir.

## 9. Sık karşılaşılan hatalar

Bunlar programın kaynak kodundaki tam iletilerdir; kullanıcıya değiştirilmeden gösterilebilir.

| Ne zaman | İleti |
|---|---|
| Policy okunamıyor (`Unreadable`) | `Yönetici ayarları okunamadı. Güvenli Mod kilitli. BT birimine bildir.` |
| Policy biçimi geçersiz (`Invalid`) | `Yönetici ayarlarının biçimi geçersiz. Güvenli Mod kilitli. BT birimine bildir.` |
| Policy güvenilmez (`Untrusted`) | `Yönetici ayarlarının güvenilir bir yönetici tarafından konulduğu doğrulanamadı. Güvenli Mod kilitli. BT birimine bildir.` |
| Policy/CA/proxy istemcisi kurulamadı (`ClientSetup`) | `Güvenli bağlantı hazırlanamadı. BT birimine bildir.` |
| EVREN'e ulaşılamıyor (`Connection`) | `EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. Sorun sürerse BT birimine veya amirine bildir.` |
| Proxy kimlik bilgisi istiyor veya kabul etmiyor (`proxy_auth`, uygulama) | `Kurumunun vekil sunucusu (proxy) kullanıcı adı ve parola istiyor ya da kayıtlı olanları kabul etmiyor. Bu bilgileri BT birimi verir.` |
| Aynı durum, komut satırı | `Vekil sunucu (proxy) kullanıcı adı ve parola istiyor. Bu bilgileri uygulamadaki düğmeyle ya da komut satırında "evren-ajan proxy" ile gir; bilmiyorsan BT birimine sor.` |
| İzin verilmeyen adres (`DestinationDenied`) | `Güvenlik kuralı bu adrese bağlantıya izin vermiyor.` |
| İzin verilmeyen istek (`RequestDenied`) | `Güvenlik kuralı bu isteğe izin vermiyor.` |
| Yönlendirme durduruldu (`RedirectDenied`) | `HTTP yönlendirmesi durduruldu.` |
| Yanıt okunamadı (`ResponseRead`) | `EVREN yanıtı okunamadı.` |
| Anahtar kasası yok (`BackendUnavailable`) | `Bu bilgisayarda güvenli anahtar saklama alanı kullanılamıyor (Windows'ta Kimlik Bilgisi Yöneticisi, Linux'ta GNOME Anahtarlığı veya KWallet). API anahtarın başka bir yere kaydedilmedi. Oturum açma ortamını kontrol et. Sorun sürerse BT birimine veya amirine bildir.` |
| Kasa kilitli/erişim yok (`AccessDenied`) | `Anahtar saklama alanı kilitli veya erişime kapalı. Kilidini açıp tekrar dene. Sorun sürerse BT birimine veya amirine bildir.` |
| Kayıtlı anahtar bozuk (`CorruptEntry`) | `Kayıtlı API anahtarı okunamadı veya bozulmuş. Kayıtlı anahtarı silip yeniden gir.` |
| Kasa işlemi başarısız (`Failed`) | `API anahtarı saklama alanında işlem tamamlanamadı. Tekrar dene. Sorun sürerse BT birimine veya amirine bildir.` |
| Denetim kaydı yeri geçersiz (`InvalidLocation`) | `Denetim kaydı yalnızca bu bilgisayardaki bir dosyaya yazılabilir.` |
| Denetim kaydı izni yok (`PermissionDenied`) | `Denetim kaydı dosyasına erişim izni yok.` |
| Denetim kaydı klasörü yok (`NotFound`) | `Denetim kaydının klasörü bulunamadı.` |
| Denetim kaydı yazılamadı (`WriteFailed`) | `Denetim kaydı yazılamadı. Diskte yer kalmamış veya dosya başka bir işlem tarafından kullanılıyor olabilir.` |
| Sistem saati okunamadı (`Clock`) | `Sistem saati okunamadı; denetim kaydı yazılamadı.` |
| Denetim kaydı tutulamadı (onay öncesi) | `Onayın kaydı tutulamadığı için gönderilmedi. Sorun sürerse BT birimine bildir.` |
| Denetim kaydı tutulamadı (değişiklik öncesi) | `İşlemin kaydı tutulamadığı için yapılmadı. Sorun sürerse BT birimine bildir.` |
| Kullanıcı ayarları kaydedilemedi | `Ayarların kaydedilemedi. Diskte yer olduğunu kontrol edip tekrar dene.` |
| WebView2 eksik (Windows, açılışta) | Bölüm 2.1'deki `Evren Ajan açılamadı.` iletisi |
| WebKitGTK 4.1 eksik (Linux, açılışta) | Bölüm 2.2'deki `Evren Ajan açılamadı.` iletisi |

Policy dosyası kullanılamadığında arayüzde kilitli anahtarlar için ayrıca şu açıklamalar görünür:
`Yönetici ayarları kullanılamadığı için maskeleme açık ve kilitli. BT birimine bildir.`,
`Yönetici ayarları kullanılamadığı için hafıza kapalı ve kilitli. BT birimine bildir.`,
`Yönetici ayarları kullanılamadığı için ekran yardımcısı kapalı ve kilitli. BT birimine bildir.`
Yönetici bir ayarı kilitlediğinde kullanıcı değiştirmeye çalışırsa ayarın yukarıdaki açıklaması
gösterilir ve değişiklik kaydedilmez.
