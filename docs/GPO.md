# Evren Ajan — GPO ile Toplu Dağıtım (Windows)

> **Önemli:** Bu belgedeki adımlar **gerçek bir Windows alan (Active Directory) ortamında
> denenmemiştir.** Adımlar Microsoft'un belgelerine ve bu depodaki MSI/policy koduna dayanır;
> üretime almadan önce bir pilot makinede ve pilot kullanıcı grubuyla deneyin. Evren Ajan resmi
> bir ürün değildir; devletin, SSB'nin ya da EVREN platformunun ürünü değildir.

Bu belge yalnızca Windows'u kapsar. Kurulum paketi `evren-ajan-gayriresmi_<sürüm>_x64.msi`,
yönetici ayarı `C:\ProgramData\evren-ajan\policy.toml` dosyasıdır. Ayrıntılar ve izin kuralları
için [`docs/BT_KILAVUZU.md`](BT_KILAVUZU.md) dosyasına bakın.

Kaynaklar (erişim 2026-12-30):

- Microsoft, "Use Group Policy to remotely install software" (KB816102):
  <https://learn.microsoft.com/en-us/troubleshoot/windows-server/group-policy/use-group-policy-to-install-software>
- Microsoft, "Group Policy preferences in Windows":
  <https://learn.microsoft.com/en-us/windows-server/identity/ad-ds/manage/group-policy/group-policy-preferences>
- Microsoft, "gpresult":
  <https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/gpresult>
- Microsoft, "icacls":
  <https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/icacls>

## 1. Dağıtım noktası (paylaşım) hazırlığı

1. Dosya sunucusunda bir klasör oluşturun, örneğin `C:\Paylasim\EvrenAjan`.
2. Bu klasörü `EvrenAjan$` (gizli paylaşım) olarak paylaşın; örneğin
   `\\dosyasunucu\EvrenAjan$`. Paylaşım izinleri yalnızca **okuma** olmalıdır:
   **Domain Computers** (bilgisayar hesapları) için **Read**; yöneticiler için Full Control.
   Bilgisayar ilkesiyle kurulumda istemci bilgisayar hesabı paylaşıma erişir; kullanıcı yazma
   izni gerekmez ve verilmemelidir.
3. NTFS izinlerinde de Domain Computers için **Read & execute** (en az Read), Administrators için
   Full Control verin.
4. Paylaşıma şunları koyun: `evren-ajan-gayriresmi_<sürüm>_x64.msi` ve `policy.toml`
   (`docs/policy.ornek.toml` dosyasını kurumunuza göre düzenleyin).
5. Paylaşımın UNC yolu istemcilerden erişilebilir olmalıdır (`\\dosyasunucu\EvrenAjan$` gibi);
   sürücü eşlemesi kullanmayın. Microsoft, paket yolunu yazarken **Browse** düğmesi yerine tam UNC
   yolunu yazmayı söyler.

Paylaşım izni örneği (dosya sunucusunda yönetici PowerShell; adları ortamınıza uyarlayın):

```powershell
New-SmbShare -Name "EvrenAjan$" -Path "C:\Paylasim\EvrenAjan" -ReadAccess "Domain Computers" -FullAccess "Domain Admins"
icacls "C:\Paylasim\EvrenAjan" /grant "Domain Computers:(OI)(CI)(RX)" "Domain Admins:(OI)(CI)(F)"
```

Bu komutlar Microsoft belgesindeki "paylaşımda pakete erişime izin ver" adımının bir örneğidir;
kurumunuzun standart paylaşım izinlerini kullanabilirsiniz. Kaynak paylaşımda yazma izni
vermeyin; istemciler yalnızca okur.

## 2. MSI'ı bilgisayar atamasıyla dağıtma

1. **Group Policy Management Console**'u (GPMC) açın.
2. Bilgisayar hesaplarını içeren OU'ya bağlı yeni bir GPO oluşturun (örnek ad:
   `Evren Ajan Kurulum`). GPO'nun kapsamını yalnızca deneme için bir bilgisayar grubu/OU'suna
   daraltın; Security Filtering'de bilgisayarların **Read** ve **Apply Group Policy** izni
   olmalıdır.
3. GPO'yu düzenleyin:
   **Computer Configuration > Policies > Software Settings > Software installation**.
4. **Software installation** üzerine sağ tıklayın: **New > Package**.
5. Açılan pencerede paketin **tam UNC yolunu yazın**:
   `\\dosyasunucu\EvrenAjan$\evren-ajan-gayriresmi_<sürüm>_x64.msi`. **Browse** kullanmayın.
6. **Open**'a basın; paket için **Assigned** seçeneğini seçip **OK**'a basın. (Published yalnızca
   kullanıcı ilkesi içindir.)
7. GPO'yu kapatın. İstemci bilgisayar bir sonraki açılışında (bilgisayar başlangıcında) paketi
   kurar; kurulum makine genelidir (`perMachine`) ve yönetici yetkisiyle çalışır.
8. İlk kurulumdan sonra `policy.toml` dosyasını ayrıca dağıtın (Bölüm 3). MSI kendi başına
   `C:\ProgramData\evren-ajan` klasörünü oluşturmaz veya izinlerini değiştirmez.

Not: MSI hiçbir şey indirmez ve WebView2 kurmaz. Windows 11'de WebView2 hazırdır; Windows 10
istemcilerde WebView2 Runtime'ı önceden kurun (bkz. `docs/BT_KILAVUZU.md`, Bölüm 2.1).

## 3. `policy.toml` dağıtımı: Group Policy Preferences > Files ve izinler

**Önce önemli bir sınır:** Microsoft'un belgelerine göre Group Policy Preferences **Files**
uzantısı dosyaları kopyalar, değiştirir, üzerine yazar veya siler ve özniteliklerini değiştirir;
**NTFS izinlerini (ACL) kendisi ayarlamaz.** Program ise `C:\ProgramData\evren-ajan\policy.toml`
dosyasının yönetici sahipliğinde ve başkaları tarafından yazılamaz olmasını şart koşar (bkz.
`docs/BT_KILAVUZU.md`, Bölüm 4). Bu yüzden dosyayı GPP Files ile kopyalayın, fakat klasörün
oluşturulması ve izinlerin verilmesi için ayrı bir başlangıç betiği (ya da bir GPP Scheduled
Task) kullanın. Bu ikisinin sırası **pilot makinede mutlaka denenmelidir**.

### 3.1 GPP Files ile dosyayı kopyalama

1. Aynı GPO'yu (veya `Evren Ajan Policy` adlı ayrı bir bilgisayar GPO'sunu) düzenleyin.
2. **Computer Configuration > Preferences > Windows Settings > Files**.
3. **Files** üzerine sağ tıklayın: **New > File**.
4. **General** sekmesinde:
   - **Source file(s):** `\\dosyasunucu\EvrenAjan$\policy.toml`
   - **Destination file:** `C:\ProgramData\evren-ajan\policy.toml`
   - **Action:** `Replace` (böylece her GPO yenilenmesinde kaynak dosya hedefe kopyalanır ve
     yönetici güncellemeleri istemcilere ulaşır; yerel değişiklikler silinir).
   - Öznitelik kutularını (Read-only, Hidden, System, Archive) işaretlemeyin.
5. **Common** sekmesinde:
   - **Apply once and do not reapply** işaretli **olmamalıdır**; aksi halde policy güncellemeleri
     istemciye yazılmaz.
   - **Remove this item when it is no longer applied** işaretlemeyin; GPO kapsamdan çıkınca dosya
     silinmesin (kaldırma için Bölüm 5'e bakın).
   - Bilgisayar ilkesi altında olduğu için "Run in logged-on user's security context" gerekmez;
     öğe SYSTEM hesabıyla çalışır.
6. **Apply** ve **OK** ile kaydedin. Klasör henüz yoksa Files öğesi ilk açılışta başarısız
   olabilir; klasörü ve izinleri 3.2'deki betik oluşturur. Betik klasörü oluşturduktan sonra bir
   sonraki yenileme/açılışta dosya kopyalanır. Pilot makinede sırayı doğrulayın; gerekirse
   dosyayı kopyalama işini de aynı betiğe taşıyın (aşağıdaki alternatif).

### 3.2 Klasör, sahip ve izinler (başlangıç betiği)

Programın istediği kural (ayrıntılar `docs/BT_KILAVUZU.md` Bölüm 4):

- `C:\ProgramData\evren-ajan` klasörünün ve `policy.toml` dosyasının sahibi SYSTEM, Administrators
  veya TrustedInstaller olmalıdır; başka hesap reddedilir.
- Klasör ve dosya sembolik bağlantı veya kavşak olmamalıdır; her seviye gerçek klasördür.
- Administrators/SYSTEM dışındaki hesaplara yazma, ekleme, öznitelik yazma, alt öğe silme veya
  izin değiştirme izni veren izin girdisi bulunmamalıdır. Kullanıcılar yalnızca okuyabilmelidir.

Betiği etki alanı denetleyicisinin SYSVOL betik klasörüne koyun, örneğin
`\\etkialani\SYSVOL\etkialani.com\scripts\evren-ajan-izin.cmd`:

```bat
@echo off
setlocal
if not exist "C:\ProgramData\evren-ajan" mkdir "C:\ProgramData\evren-ajan"
icacls "C:\ProgramData\evren-ajan" /setowner "*S-1-5-32-544"
icacls "C:\ProgramData\evren-ajan" /reset
icacls "C:\ProgramData\evren-ajan" /grant:r "*S-1-5-32-544:(OI)(CI)(F)" "*S-1-5-18:(OI)(CI)(F)" "*S-1-5-32-545:(OI)(CI)(RX)"
icacls "C:\ProgramData\evren-ajan" /inheritance:r
if exist "C:\ProgramData\evren-ajan\policy.toml" (
  icacls "C:\ProgramData\evren-ajan\policy.toml" /setowner "*S-1-5-32-544"
  icacls "C:\ProgramData\evren-ajan\policy.toml" /reset
  icacls "C:\ProgramData\evren-ajan\policy.toml" /grant:r "*S-1-5-32-544:(F)" "*S-1-5-18:(F)" "*S-1-5-32-545:(RX)"
  icacls "C:\ProgramData\evren-ajan\policy.toml" /inheritance:r
)
endlocal
```

- `S-1-5-32-544` Administrators, `S-1-5-18` SYSTEM, `S-1-5-32-545` Users'tır; Users yalnızca
  okur. `icacls` SID yazımı için `*` öneki gerekir (Microsoft `icacls` belgesi).
- Betik `SYSTEM` olarak, bilgisayar başlangıcında çalışır. GPP Files dosyayı SYSTEM olarak
  oluşturduğunda dosya, klasörün izinlerini devralır; klasörün izni doğruysa dosyanın izni de
  doğru olur. Yine de betik var olan dosyanın iznini ayrıca düzeltir. İlk açılışta sıra ters
  gelirse dosya bir sonraki açılışta düzelir; pilot makinede ilk açılıştan hemen sonra
  `icacls` çıktısını ve programın policy'yi kabul ettiğini doğrulayın.
- GPO'da betiği ekleyin: **Computer Configuration > Policies > Windows Settings > Scripts
  (Startup/Shutdown) > Startup > Add**; betiğin SYSVOL'daki UNC yolunu verin. Başka bir betik
  yoksa parametre gerekmez.

**Alternatif (sıra sorunu yaşanırsa):** GPP Files yerine/yanında bir GPP **Scheduled Task**
(Immediate Task, bilgisayar başlangıcında, SYSTEM olarak) kullanarak tek bir `.cmd` ile önce
klasörü ve izinleri oluşturup sonra `copy /Y "\\dosyasunucu\EvrenAjan$\policy.toml"
"C:\ProgramData\evren-ajan\policy.toml"` ve dosya için `icacls` çalıştırın. Bu yol da gerçek alan
ortamında denenmemiştir. Kopyalanan her yeni policy dosyasının sahibinin yönetici hesaplardan biri
olduğundan emin olun.

### 3.3 Kurumsal kök sertifika (`ca_file`) kullanıyorsanız

`policy.toml` içinde `ca_file` açıksa sertifika dosyasını da aynı yolla
`C:\ProgramData\evren-ajan\corp-ca.pem` konumuna kopyalayın ve aynı sahip/izin kurallarını
uygulayın (aynı betiğe ikinci bir GPP Files öğesi ve `icacls` satırları eklenebilir). Bu dosya
her okunduğunda yeniden denetlenir; izinleri gevşekse bağlantı kurulmaz.

## 4. Güncelleme

- **Aynı paketi yeniden kurma:** Microsoft belgesine göre Software Installation altında pakete
  sağ tıklayıp **All Tasks > Redeploy application** seçilir; bu, uygulamayı tüm makinelerde
  yeniden kurar.
- **Yeni sürüme yükseltme:** Paylaşımdaki yeni `evren-ajan-gayriresmi_<yeni sürüm>_x64.msi`
  dosyasını kullanın. MSI aynı UpgradeCode ile yeni sürüme yükseltir; eski sürüme düşürmeyi
  reddeder. GPO'da yeni MSI'ı ikinci bir **Assigned** paket olarak ekleyip eski paketi Microsoft
  belgesindeki **All Tasks > Remove** adımıyla kaldırmanız gerekebilir; "Immediately uninstall the
  software from users and computers" eski sürümü kaldırır. Bu sıra gerçek alan ortamında
  denenmediği için pilot bilgisayarda önce deneyin.
- **Policy güncellemesi:** `\\dosyasunucu\EvrenAjan$\policy.toml` dosyasını düzenleyin. GPP Files
  `Replace` öğesi dosyayı her GPO yenilemesinde kopyalar. Program policy'yi açılışta okur;
  kullanıcı programı yeniden başlatmalıdır. `policy.toml` bozuksa program Güvenli Mod'u kilitler
  ve bağlantı kurmaz (bkz. BT kılavuzu Bölüm 4.1); değişikliği pilotta doğrulayıp öyle yayın.
- **İzin betiği:** Betik her açılışta çalıştığı için var olan dosya ve klasör izinlerini tazeler.
  Betik değişirse SYSVOL'daki dosyayı güncelleyin.

## 5. Kaldırma

1. **MSI'ı kaldırma:** Software Installation altındaki pakete sağ tıklayın: **All Tasks >
   Remove**; **Immediately uninstall the software from users and computers** seçin ve **OK**'a
   basın. Microsoft belgesine göre bu, yazılımı kullanıcı ve bilgisayarlardan kaldırır. Alternatif
   olarak paketi GPO'dan çıkarmak tek başına kaldırma garantisi vermez; belgedeki Remove adımını
   kullanın. Kaldırma, program klasörünü, kısayolları ve kayıt defteri girdisini siler;
   `C:\ProgramData\evren-ajan` klasörüne dokunmaz.
2. **`policy.toml` dosyasını silme:** GPP Files öğesini kaldırmak dosyayı istemciden silmez
   ("Remove this item when it is no longer applied" işaretli değilse). Silmek için geçici bir GPP
   Files öğesiyle **Action: Delete** kullanın veya başlangıç betiğine/başka bir yönetim aracına
   `del /F /Q "C:\ProgramData\evren-ajan\policy.toml"` ekleyin. Kurumsal kök sertifika ve klasör
   de kalıcı olarak kaldırılacaksa aynı yolla silin veya yönetici olarak klasörü kaldırın.
3. **Başlangıç betiği:** Betiği GPO'dan kaldırın (**Startup > Remove**) veya GPO bağlantısını
   kaldırın. GPO kapsamdan çıkınca bilgisayar yenilemesi gerekir.
4. **Kullanıcı verileri ve anahtar:** GPO bunları silmez. Kullanıcı başına
   `%LOCALAPPDATA%\evren-ajan` klasörü (ayarlar, denetim kaydı, hafıza, kayıtlı sohbetler) ve
   Kimlik Bilgisi Yöneticisi'ndeki `evren-ajan` girdileri (EVREN anahtarı, sohbet/hafıza şifreleme
   anahtarları) kullanıcının kendi silmesiyle veya ayrı bir temizlik betiğiyle kaldırılır.
   Ayrıntılar: `docs/BT_KILAVUZU.md`, Bölüm 8.

## 6. Doğrulama (`gpresult` ile)

İstemci bilgisayarda yönetici Komut İstemi veya PowerShell'de:

```powershell
gpupdate /force
gpresult /r
gpresult /h "C:\Temp\evren-ajan-rso.html" /f
```

- `gpresult /r` özetinde GPO'nun **Applied Group Policy Objects** altında görünmesi gerekir.
  Bilgisayar kapsamı için `gpresult /scope computer /r`, ayrıntı için `gpresult /scope computer /v`
  kullanılabilir. Uzak bilgisayar için `gpresult /s <bilgisayar> /scope computer /r` çalışır;
  Microsoft belgesine göre uzak RSoP için güvenlik duvarında gerekli giriş kuralları gerekir.
- `gpresult /h` ile yazılan HTML raporda şunları arayın:
  - **Computer Configuration > Policies > Software Settings > Software Installation** altında
    `Evren Ajan (gayriresmi)` paketi **Assigned** olarak görünür.
  - **Computer Configuration > Policies > Windows Settings > Scripts > Startup** altında
    `evren-ajan-izin.cmd` betiği görünür.
  - **Computer Configuration > Preferences > Windows Settings > Files** altında `policy.toml`
    öğesi görünür (Tercihler raporun ayrı bölümündedir).
- İsteğe bağlı ayrıntı için **Event Viewer > Applications and Services Logs > Microsoft >
  Windows > GroupPolicy > Operational** günlüğüne bakın.
- Kurulum ve policy'yi istemcide doğrulayın:

```powershell
Get-ItemProperty "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*" |
  Where-Object DisplayName -eq "Evren Ajan (gayriresmi)" |
  Select-Object DisplayName, DisplayVersion
& "C:\Program Files\Evren Ajan (gayriresmi)\evren-ajan.exe" --version
icacls "C:\ProgramData\evren-ajan"
icacls "C:\ProgramData\evren-ajan\policy.toml"
```

- `evren-ajan.exe --version` çıktısı `evren-ajan <sürüm>` olmalıdır. `icacls` çıktısında sahip
  Administrators/SYSTEM/TrustedInstaller olmalı; Users dışındaki hesaplara yazma izni
  görünmemelidir. Programı açıp bağlantı denemesi yapın; policy reddedilirse arayüzde
  `docs/BT_KILAVUZU.md` Bölüm 4.1'deki iletilerden biri görünür.

## 7. Denenmeyenler ve dikkat

- Bu adımların hiçbiri gerçek bir etki alanında, gerçek bir dosya sunucusu paylaşımıyla veya
  gerçek bir istemcide denenmedi. Özellikle GPP Files ile başlangıç betiğinin ilk açılıştaki
  sırası, yeni sürüme yükseltmede eski/yeni paketlerin davranışı ve `gpresult` raporundaki tercih
  öğelerinin görünümü pilotta doğrulanmalıdır.
- MSI dosyaları henüz imzasız olabilir; SmartScreen uyarısı Microsoft belgelerinde yer almayan
  istemci etkileşimi doğurabilir. WebView2 kurulu olmayan istemcilerde uygulama açılmaz.
- MSI'ın GPO ile atanması bilgisayar açılışında kurulum gerektirir; kullanıcı oturumu açıkken
  yeni paket hemen görünmeyebilir. GPP Files ve betikler için `gpupdate /force` sonrası ilgili
  istemci tarafı uzantılarının çalışması gerekir; kesin sonuç için yeniden başlatma önerilir.
