# Evren Ajan Kullanıcı Kılavuzu

Bu kılavuz, bilgisayarda komut yazılan siyah pencereyi (terminal) hiç kullanmamış bir öğretmen ya da memur için yazıldı. Adımları sırayla uygulayabilirsin.

## 1. Bu program nedir, ne değildir?

- **Evren Ajan** açık kaynaklı ve ücretsiz bir masaüstü yardımcısıdır. Yazı, tablo ve belge işlerinde yapay zekâdan yardım alırsın.
- Program **gayriresmidir**. Devletin, SSB'nin ya da EVREN platformunun resmi ürünü değildir; bu kurumlarla resmi bir bağı yoktur. Gönüllülerin çalışmasıdır.
- Kaynak kodu MIT lisansıyla herkese açıktır. Ayrıntı için bkz. [README.md](../README.md).
- Ücret, abonelik, reklam ve kullanım takibi yoktur.
- Yapay zekâ için EVREN'in servisi (EVREN LLM API) kullanılır. EVREN'in kendi kullanım şartlarını sen kabul edersin; anahtarını sen alırsın.
- Güvenli Modda yazdıkların ve dosyalarından alınan bilgiler yalnızca EVREN'e gider.

## 2. Başlamadan önce

Gerekenler:

- Windows ya da Pardus (Linux) kurulu bir bilgisayar.
- İnternet bağlantısı.
- EVREN anahtarı (`evren_llm_` ile başlar). Anahtarı EVREN portalından kendin alırsın; portalın adresini kurumundan, BT biriminden ya da EVREN'in duyurularından öğrenirsin.

Henüz hiçbir sürüm yayımlanmadı; GitHub'daki Releases sayfasında indirilebilir dosya yoktur. Aşağıdaki adımlar ilk sürüm yayımlandığında geçerli olacak. O zamana kadar kurulum yapma.

<!-- T6.7/T6.8: kurulum adımları -->

### Windows (MSI)

1. **Dosyayı nereden al:** Projenin GitHub "Releases" sayfasından: <https://github.com/EmreCogac/Evren-Ajan/releases>. E-posta, mesaj ya da paylaşım sitesinden gelen dosyayı kurma.
2. **Dosyanın adı:** `evren-ajan-gayriresmi_<sürüm>_x64.msi`. Sürüm numarası dosya adında yazar.
3. **Uyarı:** Dosya kod imzalı değildir, bu yüzden Windows bir uyarı gösterebilir. Uyarı dosyanın zararlı olduğu anlamına gelmez; ama dosyanın gerçekten bu projeden geldiğini sen de kontrol etmelisin:
   - Dosyayı yukarıdaki Releases sayfasından mı indirdin?
   - Dosyanın özeti, sürümle birlikte yayımlanan `SHA256SUMS` dosyasındakiyle aynı mı? (Nasıl bakılır: [BT kılavuzu 3](BT_KILAVUZU.md).)

   İkisine de "evet" diyemiyorsan kurma; BT birimine sor.
4. **Kurulum:** Dosyaya çift tıkla. Program bu bilgisayarın tüm kullanıcılarına kurulur (makine geneli); yönetici yetkisi istenirse BT biriminden yardım iste.
5. **WebView2:** Windows 11'de gereken Microsoft Edge WebView2 Runtime hazır gelir. Program açılmaz ve "Evren Ajan açılamadı" yazarsa BT biriminden bu bileşeni kurmasını iste ([BT kılavuzu 2.1](BT_KILAVUZU.md)).
6. **Güncelleme:** Yeni sürümün dosyasına çift tıkla; eski sürümün üstüne kurulur. Önce programı kapat; açık kalırsa kurulum onu kapatabilir ve yarım kalan işin kaybolabilir. Sürüm numarası daha küçük olan dosya kurulmaz, kurulu sürüm çalışmaya devam eder. Sürüm numarası aynı olan başka bir dosyayı da eskisini kaldırmadan üstüne kurabilirsin. Ama Windows bu durumda hangisinin daha yeni olduğunu bilemez: en son hangi dosyayı kurarsan o kalır. Bu yüzden sana en son gönderilen dosyayı kullan.
7. **Kaldırma:** Windows Ayarlar > Uygulamalar listesinden programı seçip kaldır. İstersen `C:\Program Files\Evren Ajan (gayriresmi)` klasöründeki "Evren Ajan (gayriresmi) kaldır" kısayolunu da kullanabilirsin. Kaldırma program dosyalarını ve kısayolları siler; ayarlarını, anahtarını ve kayıtlı konuşmalarını silmez. Hepsini silmek için [gizlilik beyanı](GIZLILIK.md) bölüm 2'ye bak.

### Pardus / Debian (.deb)

1. **Dosyayı nereden al:** Yukarıdaki Releases sayfasından. Dosyanın adı `evren-ajan-gayriresmi_<sürüm>_amd64.deb`.
2. **Desteklenen sürümler:** Pardus 23 ve 25, Debian 12 ve 13. Pardus 21'de program çalışmaz ([BT kılavuzu 2.2](BT_KILAVUZU.md)).
3. **Özet kontrolü:** `.deb` dosyasının yanına sürümün `SHA256SUMS` dosyasını koy, klasörde bir terminal aç ve yaz:

   ```
   sha256sum --check --ignore-missing SHA256SUMS
   ```

   Çıktıda `OK` yazmalı. `FAILED` yazarsa kurma; dosyayı yeniden indir ([SURUM.md](SURUM.md)).
4. **Kurulum:** Aynı klasörde şunu yaz; sudo şifreni sorabilir:

   ```
   sudo apt-get install --yes ./evren-ajan-gayriresmi_<sürüm>_amd64.deb
   ```

   `--no-install-recommends` ekleme. Anahtarın saklanması için `gnome-keyring` (ya da KWallet) gerekir; BT birimi kurar.
5. **WebKitGTK:** Program açılmaz ve "WebKitGTK 4.1" yazarsa BT biriminden `libwebkit2gtk-4.1-0` paketini kurmasını iste ([BT kılavuzu 2.2](BT_KILAVUZU.md)).
6. **Güncelleme:** Yeni `.deb` dosyasıyla aynı komut. Yeniden kurmak için komuta `--reinstall` ekle.
7. **Kaldırma:** `sudo apt-get remove --yes evren-ajan-gayriresmi`. Belgeleri de silmek için `remove` yerine `purge` yaz. Ayarların ve anahtarın silinmesi için [gizlilik beyanı](GIZLILIK.md) bölüm 2'ye bak.

## 3. İlk açılış: kurulum sihirbazı

Programı ilk açtığında altı adımlı kurulum sihirbazı başlar. Her adımda küçük bir resim, üstte kaçıncı adımda olduğun ve altta “Takıldım” yardımı olur. Geri dönmek için “Geri” düğmesi vardır.

1. **“Hoş geldin”**: Programın ne yaptığı ve bilgisayarından ne çıktığı kısaca yazar. “Başla” düğmesine bas.
2. **“EVREN'den anahtar al”**: Anahtarın nasıl alınacağı adım adım anlatılır. Tarayıcını açıp EVREN portalına girersin. Portalda e-Devlet ile giriş yaparsın; bu giriş yalnızca tarayıcında olur. Yeni bir anahtar oluşturup kopyalarsın. Portalın adresi ekranda yazar; “Portalı aç” düğmesi önce adresi gösterip onay sorar, sonra tarayıcıda açar (“Tarayıcıda aç”). Program e-Devlet şifreni, kimlik bilgini veya çerezlerini hiçbir zaman istemez. Hazır olunca “Anahtarım hazır” düğmesine bas.
3. **“Anahtarını yapıştır”**: Kopyaladığın anahtarı “EVREN anahtarı” kutusuna yapıştır (Ctrl ve V) ya da “Panodan al” düğmesini kullan. Anahtar noktalarla gizli görünür; kontrol etmek için “Anahtarı göster”, tekrar gizlemek için “Anahtarı gizle” düğmesini kullan. Anahtar `evren_llm_` ile başlar. `evren_plt_` ile başlayan anahtar burada çalışmaz: “Bu tür anahtar (evren_plt_) burada çalışmaz. evren_llm_ ile başlayan anahtarı kullan.” Sorun yoksa “Anahtarı kaydet” düğmesine bas.
   - Anahtar, programın senin adına EVREN'i kullanmasını sağlayan uzun bir yazıdır. Kimseyle paylaşma, e-posta ile gönderme.
   - Anahtar bu bilgisayarın güvenli kasasında, yani işletim sisteminin kimlik bilgisi kasasında saklanır (Windows'ta Kimlik Bilgisi Yöneticisi, Pardus/Linux'ta GNOME Anahtarlığı veya KWallet). Düz bir dosyaya yazılmaz.
   - Bu bilgisayarda zaten kayıtlı bir anahtar varsa “Kayıtlı anahtarla devam et” düğmesi de görünür.
4. **“EVREN kullanım şartları”**: Şartların metnini kutunun içinde oku (uzunsa aşağı kaydır). Okuduktan sonra “Şartları okudum ve kabul ediyorum.” kutusunu işaretle ve “Onayla ve devam et” düğmesine bas. Kutuyu işaretlemeden devam edemezsin; program şartları senin adına kabul etmez. Kabul etmek istemiyorsan programı kapatman yeterli; onayın olmadan hiçbir şey gönderilmez. Şartları daha önce onayladıysan “Kullanım şartlarını daha önce onayladın.” yazar ve “Devam et” ile ilerlersin. Şartlar değişirse yeni metni okuyup yeniden onaylaman istenir.
5. **“Hafıza (isteğe bağlı)”**: Hafıza kapalı başlar; açmak zorunda değilsin. Açmak istersen “Hafızayı aç” kutusunu işaretle. İstemezsen “Şimdilik geç” düğmesine bas ve “Devam et” ile ilerle. Ayrıntılar için 7. bölüme bak.
6. **“Bağlantıyı deneyelim”**: Program EVREN'e bağlanmayı dener. Bağlantı çalışırsa “Bağlantı çalışıyor. Kurulum tamam.” yazar; günlük kalan kullanım hakkın da gösterilir. “Programı aç” düğmesine basınca sohbet ekranı gelir. Bağlanamazsa “Bağlantı sorunu” ekranı çıkar; “Tekrar dene”, “Anahtarı değiştir” ve “Şartları oku” düğmeleri vardır. Bağlantı kurulup da kullanılabilir model görünmezse “Bağlantı kuruldu ama kullanabileceğin bir model görünmüyor. BT birimine bildir.” yazar; “Yeniden dene” düğmesine basabilirsin.

Sonraki açılışlarda anahtarın ve şart onayın duruyorsa program doğrudan sohbet ekranını açar.

## 4. İlk iş: sınıf listesinde ortalamalar

İlk denemede asıl dosyan üzerinde çalışma; bir kopyasını al. Örneğin dosyayı `Masaüstü\deneme` gibi ayrı bir klasöre kopyala ve programda o klasörü seç. Aşağıdaki sınıf, öğrenci ve not adları uydurmadır.

1. Kopyaladığın Excel dosyasını (`7-A-puan-listesi.xlsx`) bu klasöre koy. Program `.xlsx` ve `.ods` dosyalarını açar. Eski `.xls` ya da `.csv` dosyaları için dosyayı Excel'de ya da LibreOffice'te `.xlsx` veya `.ods` olarak kaydet.
2. Sohbet ekranında soldaki menüdeki “Klasör seç” düğmesine (ya da mesaj kutusunun altındaki aynı adlı küçük düğmeye) bas ve deneme klasörünü seç. Bundan sonra yardımcı yalnızca bu klasöre erişebilir. Klasörün yanındaki “Değiştir” ile başka klasör seçersin; adına basınca tam yolunu görürsün. “Yeni sohbet”, “Sohbetler” listesi, “Ayarlar” ve “Hakkında” da soldaki menüdedir; anahtarı “Ayarlar” > “Anahtar” bölümünden değiştirirsin. Pencere darsa menü üstte bir çubuk olur ve “Menü” düğmesiyle açılır. Klasör düğmesinin yanındaki küçük “Otomatik” düğmesi yanıtı hangi yapay zekâ modelinin yazacağını gösterir; basıp listeden başka bir model seçebilirsin, seçimin saklanır ve bir sonraki mesajından itibaren geçerli olur. “Otomatik” önceden belirlenmiş bir sıradan ilk uygun modeli kullanır; bu sıra gerçek EVREN hizmetiyle henüz ölçülmedi. Bilmiyorsan olduğu gibi bırak.
3. “Mesajın” kutusuna şunu yaz:

   > Klasördeki puan listesinden sınıf ortalamasını hesapla ve her öğrencinin ortalamasını yeni bir sütuna ekle.

   “Gönder” düğmesine bas ya da Enter'a bas (yeni satır için Shift ve Enter).
4. Yardımcı dosyayı okur, gerekirse eksik bilgileri sorar (hangi sütunun ne olduğu, boş notun nasıl sayılacağı, sınıf düzeyi gibi). Bilmediğini uydurmaz; boş notu sormadan sıfır saymaz. Yanıtları yazıp gönder.
5. Dosyayı değiştirmek istediğinde onay sorusu çıkar (bkz. 5. bölüm). “Dosya” alanında kopyanın adı (`7-A-puan-listesi.xlsx`) yazmalı. “Yapılacak değişiklik” alanını oku, doğruysa “İzin ver” düğmesine bas.
6. İş bitince dosyayı Excel ya da LibreOffice'te kendin aç. Yeni ortalama sütununu kontrol et; formüllerin sonucu dosya açılınca görünür. Örneğin Deneme Çağlar'ın 80 ve 90 notlarının ortalaması 85 olur; Örnek Işık'ın 55 ve boş notu olan satırında ortalama yerine bir uyarı yazabilir. Sonucu imzalamadan ya da göndermeden önce mutlaka kendin kontrol et.
7. Yanlış bir şey olduysa ya da fikrini değiştirdiysen sohbette “Geri al” düğmesine bas. Program son değişikliği geri alır ve dosya adıyla birlikte değişikliğin geri alındığını yazar. “Geri al” yalnızca program açıkken çalışır; her basışta bir önceki değişiklik geri alınır.

## 5. Onay sorusu

Yardımcı bir dosyayı değiştirmek, silmek ya da geri alınamayan bir işlem yapmak istediğinde ekrana bir soru gelir. Okuma için soru sorulmaz; yazma, silme ve komut için izin istenir. Yalnızca seçtiğin klasörün içindeki dosyalara erişebilir.

1. Başlığı oku: normal işlerde “Bu işleme izin veriyor musun?”, silmede “Dikkat: silme izni isteniyor”, geri alınamayan işte “Dikkat: geri alınamayan bir işlem için izin isteniyor” yazar.
2. Üç alana bak: “İşlem” (ne yapılacak), “Dosya” (hangi dosya, seçtiğin klasörün içinde mi?) ve “Yapılacak değişiklik” (dosyada ne değişecek). Ayrıntı yoksa “Bu işlem için ayrıntı yok.” yazar; bu durumda daha da dikkatli ol.
3. Silme sorusunda “Aşağıdakiler silinecek. Emin değilsen Reddet düğmesine bas.” uyarısı çıkar; onaylamak için “Evet, silinsin” düğmesine basılır. Geri alınamayan işte “Bu işlem bir kez yapıldıktan sonra geri alınamaz. Bir sayfa resim olarak gönderiliyorsa üzerindeki ad, kimlik numarası gibi bilgiler gizlenemez.” uyarısı çıkar; onaylamak için “Evet, yapılsın” düğmesine basılır.
4. Emin değilsen “Reddet” düğmesine bas. “Reddet” başta seçilidir ve hiçbir şey yapılmaz. Yanıtı tamamen durdurmak için “Yanıtı durdur” düğmesine basabilirsin.
5. Onaylamak istiyorsan “İzin ver” düğmesine bas. Bu düğme, çift tıklamayla yanlışlıkla onaylanmasın diye kısa bir an tıklanamaz; hazır olunca bas.
6. Soruyu kapatmak (Esc dahil) ret demektir. Hiçbir şey yapılmaz. Soru geçerliliğini kaybettiyse “Onay sorusu artık geçerli değil (süre dolmuş ya da işlem durmuş olabilir). Hiçbir şey onaylanmadı.” yazar.

Yardımcı doğrudan yalnızca düz metin dosyaları yazar (txt, md, csv, json gibi); çift tıklanınca bir şey çalıştırabilecek dosyaları ve CSV içine formül yazmaz. Tablo ve yazı için Excel ve Word dosyası oluşturmasını iste.

## 6. Kişisel veriler

“Kişisel verileri gizle” ayarı başta açıktır. Açıkken yazdıkların EVREN'e gönderilmeden önce bazı bilgiler kodlarla değiştirilir (örneğin `[[TCKN_1_c3fa]]`); yanıt ekrana gelirken gerçek değerler geri konur.

- **Gizlenenler:** TC kimlik numarası, IBAN, telefon ve e-posta. Ayarın kendi anlatımı şöyle: “Maskeleme kalıbı belli olan bilgileri tanır: TC kimlik numarası, IBAN, telefon, e-posta. Adları, adresleri ve sağlık bilgisini tanımaz.”
- **Gizlenmeyenler:** Adlar, adresler ve sağlık bilgisi (tanı, hastalık, ilaç gibi). Bunlar için kendi listene ekleme yapmalısın.
- **Gizleme listesi:** “Ayarlar” > “Gizlilik” bölümünde “Gizleme listesi” vardır. “Gizlenecek ad veya sözcük” kutusuna adı yazıp “Listeye ekle” düğmesine bas. Çıkarmak için “Çıkar” düğmesine bas. Liste program kapanınca silinir. Sohbet geçmişi açıksa, o sohbette listede olan adlar sohbetle birlikte şifreli saklanır ve sohbeti açtığında listeye yeniden eklenir. Daha eski bir sürümle saklanmış sohbetlerde adlar yoktur; onları yeniden eklemen gerekir, sen ekleyene kadar program sohbeti her açışında hatırlatır. Maskeli yapılmış bir sohbeti yeniden açtığında, ayar o sırada kapalı olsa bile o sohbette maskeleme açık kalır (eski sürümle saklananlar da maskeli sayılır).
- **Taranmış PDF'ler:** İçindeki yazı resim olan (taranmış) PDF sayfalarındaki bilgiler maskelenemez. Sayfa resim olarak EVREN'e gönderilir; onay sorusunda bunun uyarısı çıkar. Böyle bir sayfayı göndermeden önce gizlilik gerektirip gerektirmediğini düşün.
- **Çıktıyı bir insan kontrol eder:** Program taslak üretir ve hata yapabilir. Göndereceğin ya da imzalayacağın her belgeyi kendin okuyup kontrol et.
- “Gizlilik” bölümünde “Maskeleme neyi tanımaz?” başlığı ve “Bunları gizlemek için aşağıdaki listeye ekle.” notu da vardır. Maskeyi kapatırsan program önce sorar: “Maskeleme kapatılsın mı?” Kapatmak istemiyorsan “Vazgeç”; yine de kapatmak istiyorsan “Yine de kapat” düğmesine bas.

Verilerin hangi durumda, kime gittiğini ve bilgisayarda nerede saklandığını, nasıl silineceğini [gizlilik beyanı](GIZLILIK.md) ayrıntılı anlatır.

## 7. Hafıza

Hafıza başta kapalıdır. Açmak zorunda değilsin.

- **Ne saklar:** Ajanın sonraki sohbetlerde işine yarayacak kısa notlar. Notlar Hakkımda, Kurallar, Son oturum, Açık işler ve Serbest notlar başlıklarına ayrılır (örneğin yazı üslubun ya da sık yaptığın işler).
- **Nerede durur:** Notlar bu bilgisayarda, programın kendi kayıt klasöründe şifreli tek bir dosyada saklanır (Windows'ta `%LOCALAPPDATA%\evren-ajan`, Pardus/Linux'ta `~/.local/share/evren-ajan`). Şifreleme anahtarı işletim sisteminin güvenli kasasındadır. Düz dosya tutulmaz.
- **EVREN'e giden kısım:** “Notlar bu bilgisayarda şifreli saklanır. Ajan bir notu kullandığında, o bilgi EVREN'e gönderilir.”
- **Açmak:** “Ayarlar” > “Hafıza” bölümünde “Hafıza” anahtarını “Açık” yap; ya da sihirbazdaki “Hafızayı aç” kutusunu işaretle.
- **Görmek ve düzeltmek:** “Ayarlar” > “Hafıza” bölümü (“Ajan benim hakkımda ne biliyor?”) kayıtları başlıklara göre listeler. “Düzelt” düğmesine bas, “Kaydın metni” kutusundaki yazıyı değiştir ve “Kaydet” düğmesine bas; vazgeçmek için “Vazgeç”.
- **Silmek:** Kaydın yanındaki “Sil” düğmesine bas, onay sorusunda “Kaydı sil” düğmesine bas. Hepsini silmek için “Tüm kayıtları sil” düğmesine bas, onay sorusunda “Hepsini sil” düğmesine bas. Bu işlem geri alınamaz.
- **Kapatmak:** “Hafıza” anahtarını “Kapalı” yap. Kapatmak kayıtları silmez; silmek için ayrıca silmen gerekir.
- **Uyarı:** “Buraya öğrencilerin veya başkalarının sağlık bilgisini, adını ya da başka özel bilgisini yazma. Maskeleme ad ve sağlık bilgisini tanımaz.” Hafızaya TC kimlik numarası, IBAN ve anahtar kaydedilmez.
- Yönetici bir ayarı sabitlediyse değiştiremezsin: “Bu ayarı yönetici belirlemiş; buradan değiştirilemez.”
- Sohbet geçmişi hafızadan ayrıdır; aşağıya bak.

### Sohbet geçmişi

Sohbet geçmişi başta kapalıdır. Kapalıyken konuşma program kapanınca kaybolur.

- **Açmak:** Sohbet ekranında “Sohbetler” başlığının altındaki “Geçmişi aç” düğmesine bas, ya da “Ayarlar” > “Gizlilik” bölümündeki “Sohbet geçmişi” kutusunu işaretle. Açıkken her konuşma ilk mesajından itibaren kendiliğinden saklanır.
- **Nerede durur:** Yalnızca bu bilgisayarda, şifreli. Bu bilgisayarda senin hesabını kullanan herkes sohbetleri açabilir.
- **Açmak ve silmek:** “Sohbetler” listesinden bir sohbeti seçip devam edebilirsin. Çalışma klasörü kendiliğinden değişmez. Her satırdaki silme düğmesi o sohbeti, “Saklanan tüm sohbetleri sil” düğmesi hepsini siler. Silme geri alınamaz.
- **Kapatmak:** Kapatınca yeni konuşmalar saklanmaz; eski kayıtlar silene kadar durur.
- Yalnızca EVREN ile yapılan konuşmalar saklanır. Yöneticin sohbet geçmişini kapatmış olabilir.

## 8. Hazır işler

“Hazır işler”, ajana bir işin nasıl yapılacağını anlatan hazır yazılardır. Ağ erişimi veya ek yetki veremezler. “Ayarlar” > “Hazır işler” bölümünde “Programla gelen” işleri görürsün. Kendi yazını “Dosyadan ekle” ile seçebilir, “Eklemeden önce oku” ile bakabilir, “Ekle” ile ekleyebilirsin; senin eklediğini “Kaldır” ile kaldırabilirsin. Kimden geldiğini bilmediğin yazıyı ekleme.

- **Resmi yazı:** Kurum adına üst yazı, cevap yazısı, olur gibi resmî yazı taslakları.
  > Örnek Ortaokulu Müdürlüğü adına İlçe Millî Eğitim Müdürlüğüne bilgisayar onarımı hakkında bir üst yazı taslağı hazırla.
- **Dilekçe:** Kendi adına bir makama verilen dilekçe (izin, nakil, şikâyet, bilgi edinme).
  > Yıllık izin almak için bir dilekçe yaz.
- **Tutanak:** Olay, teslim ya da tespit tutanağı.
  > Okulda kırılan pencere camı için bir hasar tutanağı hazırla.
- **Toplantı tutanağı ve karar defteri:** Kurul, komisyon ve zümre toplantıları.
  > Zümre toplantısı için bir toplantı tutanağı hazırla.
- **Not çizelgesi:** Excel ve ODS sınıf listesi, not ortalaması, geçti/kaldı, sıralama ve istatistik. Resmî kayıt değildir; sonucu öğretmen kontrol eder.
  > Klasördeki puan listesinden sınıf ortalamasını hesapla ve her öğrencinin ortalamasını ekle.
- **BEP:** Özel eğitim ihtiyacı olan öğrenci için BEP taslağı ve toplantı tutanağı. Tanı koymaz; öğrencinin adı yerine kod kullanılır.
  > Özel eğitim ihtiyacı olan bir öğrenci için BEP taslağı hazırla; öğrencinin adı yerine Ö-1 kodunu kullan.
- **Beni tanı:** Sana birkaç kısa soru sorup nasıl çalıştığını, nasıl hitap edilmesini ve yazılarının nasıl olmasını istediğini öğrenir; istersen bunları hafızaya kaydeder. Bunun için hafıza açık olmalı; kapalıysa kaydedemez ve nereden açacağını söyler. Her kaydı önce sana gösterip onayını ister; sağlık, siyasi görüş, kimlik numarası gibi hassas bilgileri kaydetmez.
  > Beni tanı; tercihlerimi öğren.

## 9. Ekran yardımcısı (isteğe bağlı, yalnızca Windows)

Ekran yardımcısı, ajanın senin seçtiğin programların penceresindeki yazıları okumasını ve sana sorarak
tıklamasını ya da yazmasını sağlar. Kapalı olarak gelir. Linux ve Pardus'ta yoktur.

- **Açmak:** Ayarlar > Ekran yardımcısı. Açmadan önce çıkan uyarıyı oku. Sonra çalışabileceği
  programları açık pencerelerden ya da dosyadan seç. Açık bir sohbet varsa "Yeni sohbet" ile başla.
- **Neler gider:** Okunan yazı modele gönderilir. Ad, sağlık bilgisi gibi serbest yazılar gizlenmez.
  Şifre kutuları okunmaz, resim alınmaz.
- **Onay:** Her okuma, tıklama ve yazma için sana sorulur; tıklama ve yazma geri alınamaz.
  Onayladıktan sonra fareyi bırak: işlem, fare kısa bir süre durunca başlar. Başladıktan sonra fare
  oynarsa ya da tıklanırsa yapılmaz; fare iki saniye içinde hiç durmazsa da yapılmaz.
  Boşluk ve Enter tuşlarını da bırak: iki saniye içinde bırakılmazsa işlem yapılmaz.
- **Pencere değişirse:** Sen onaylayana kadar penceredeki kutular ya da listeler değişmişse (örneğin
  program başka bir kayda geçmişse) işlem yapılmaz. Düz yazı olarak gösterilen bilgiler her zaman
  denetlenemez; onaylamadan önce programda doğru kayıtta olduğuna bak.
- **Durdurmak:** Alttaki çubuktaki "Durdur" düğmesine ya da bu pencerede Esc tuşuna bas. Programda
  işlem yapılırken fareyi oynatmak ya da Esc'e basmak da durdurur. Başka bir pencere öndeyken çubuğu
  göremeyebilirsin.
- **Seçilemeyenler:** Tarayıcılar, parola yöneticileri, sistem ayarları ve yönetici yetkisiyle çalışan
  programlar seçilemez.

## 10. Bir sorun olursa

| Ne yazar | Ne demek | Ne yapmalısın |
|---|---|---|
| “EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. Sorun sürerse BT birimine veya amirine bildir.” | EVREN'e ulaşılamıyor. İnternet yok ya da kurum ağı engelliyor olabilir. | İnterneti kontrol et; “Tekrar dene” düğmesine bas. Anahtarın yanlışsa “Anahtarı değiştir”. Sorun sürerse BT birimine veya amirine bildir. |
| “EVREN bu anahtarı kabul etmedi. Anahtarını kontrol et; gerekirse portaldan yenisini al.” | Anahtar yanlış, silinmiş ya da geçersiz. | Anahtarını kontrol et; gerekirse portaldan yeni anahtar al ve “Anahtarı değiştir” ile gir. |
| “Bu tür anahtar (evren_plt_) burada çalışmaz. evren_llm_ ile başlayan anahtarı kullan.” | Platform anahtarı bu programda geçmez. | `evren_llm_` ile başlayan anahtarı kullan. |
| “Kredin bitmiş görünüyor. EVREN portalındaki Kredi Merkezi'ne bak, sonra tekrar dene.” | Kullanım kredisi yetmiyor. | EVREN portalındaki Kredi Merkezi'ne bak; sonra “Tekrar dene” düğmesine bas. |
| “EVREN şu anda yoğun. Biraz bekleyip tekrar dene.” | EVREN geçici olarak meşgul. | Biraz bekle, sonra “Tekrar dene” düğmesine bas. |
| “Bu ayarı yönetici belirlemiş; değiştirilemez.” | Ayarı BT birimin (yönetici) sabitlemiş. | Değiştirmeye çalışma; gerekirse BT birimine sor. |
| Dosya başka bir programda açık. O programı kapatıp yeniden dene. | Dosya Excel, Word ya da başka bir programda açık. | Dosyayı açan programı kapatıp işlemi yeniden dene. |
| Dosya çok büyük olduğu için açılmadı. | Dosya izin verilen boyuttan büyük (Office dosyalarında 50 MB, düz metin ve değiştirilecek dosyalarda 5 MB sınırı var). | Daha küçük bir dosyayla ya da dosyanın bir parçasıyla çalış. 5 MB'tan büyük dosyalar değiştirilemez. |

## 11. Sık sorulan sorular

**Ücreti var mı?** Hayır. Ücret, abonelik, reklam ve kullanım takibi yoktur. Program ücretsizdir. EVREN anahtarını kendi şartlarınla kullanırsın; kredi ve kota EVREN'in kendi hesabına bağlıdır. Günlük kalan kullanım hakkın durum çubuğunda yazar.

**Verilerim nereye gidiyor?** Güvenli Mod açıktır ve kapatılamaz (“Güvenli Mod açık” rozeti). Güvenli Modda yazdıkların ve dosyalarından alınan bilgiler yalnızca EVREN'e gider; başka bir yere gönderilmez. Program izin verilmeyen adreslere bağlantı kurmaz. Taranmış PDF sayfası gibi resim olarak gönderilen belgeler de EVREN'e gider.

**Kimler görebilir?** EVREN'e giden metni EVREN tarafı görür; EVREN'de kimin neye erişebileceği bu depodan bilinmez, EVREN'in kendi kurallarına bağlıdır. Gizli kalması gereken ad, adres, sağlık bilgisi gibi şeyleri yazmadan önce düşün; maskeleme bunları tanımaz. Bu bilgisayarda anahtar işletim sisteminin güvenli kasasında, hafıza ve saklanan konuşma şifreli durur. Denetim kaydına zaman, araç ve hedef yazılır; içerik yazılmaz.

**İnternet olmadan çalışır mı?** Hayır. Yapay zekâ EVREN'de olduğu için internet gerekir. Bağlantı yoksa “Bağlantı sorunu” ekranı çıkar.

**Her şeyi nasıl kaldırırım?** Programı kaldırma adımları için bkz. 2. bölüm. Programı kaldırmak ayarlarını, anahtarını ve kayıtlı konuşmalarını silmez. Hepsini silmek için şunları kendin yapabilirsin ([gizlilik beyanı](GIZLILIK.md) bölüm 2):

1. “Ayarlar” > “Anahtar” > “Anahtarı sil” ile anahtarı sil; onay sorusunda “Sil” düğmesine bas. Anahtar işletim sisteminin güvenli kasasından silinir.
2. “Ayarlar” > “Hafıza” bölümünde “Tüm kayıtları sil” ve onayda “Hepsini sil” ile hafızayı sil.
3. “Ayarlar” > “Gizlilik” bölümünde “Saklanan tüm sohbetleri sil” ile saklanan sohbetleri sil.
4. Kayıt klasörünü (`%LOCALAPPDATA%\evren-ajan` ya da `~/.local/share/evren-ajan`) silersen ayarlar, denetim kaydı ve kalan kayıtlar da silinir. Gizleme listesi ayrıca kaydedilmez; program kapanınca kaybolur.
