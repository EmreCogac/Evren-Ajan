# Ekran yardımcısı denemesi (T7.1): Windows UI Automation

**Sonuç: Devam edilebilir, ama dar kapsamla.** Ekran görüntüsü almadan ve bu depoda `unsafe` yazmadan
pencere okunabiliyor, düğmeye basılabiliyor ve metin yazılabiliyor. Buna karşılık okuma eksik kalabiliyor,
eylemler hedef pencereyi öne getiriyor ve takılan pencereye karşı kütüphanede zaman aşımı yok.

Deneme: 2026-12-25, Windows 11. Depo dışında atılabilir bir Rust programı (`#![forbid(unsafe_code)]`)
ve kendi açtığı WinForms ve WPF sınama pencereleri. Gerçek Not Defteri açılmadı (eski sekmeleri geri
getirebilir); yerine aynı pencerede çok satırlı kutu ve RichTextBox kullanıldı.

## Yol karşılaştırması

| Yol | Lisans | Bakım | Değerlendirme |
|---|---|---|---|
| `uiautomation` 0.26.0 | Apache-2.0 | 2022'den beri, 125 sürüm, son: 12.12.2026 | **Öneri.** Küçük ağaç (`windows` ailesi + kendi makrosu) |
| `xa11y` 0.17.1 | MIT | 9 aylık, çok hareketli | Yedek. Girdi ve ekran görüntüsü kodu hep içinde; Linux bağımlılıklarında bakımsız crate uyarısı |
| `windows` (doğrudan) | MIT/Apache-2.0 | Microsoft | Elendi: depoda `unsafe` gerekir |
| `terminator-rs` | standart dışı | Aralık 2025'te kalmış | Elendi |
| `actl-uia`, `robost-uia`, `autp-uia` | MIT (/Apache) | Çok yeni, çok az kullanım | Elendi |
| `winsafe`, `accesskit` | MIT (/Apache) | Sürüyor | UIA istemcisi değil; `winsafe` yardımcı olarak uygun |
| PowerShell / .NET yardımcısı | — | — | Denenmedi; kurum kısıtlarında (AppLocker vb.) engellenebilir |

`cargo audit`: `uiautomation` + `winsafe` ile (22 paket) uyarı yok. `xa11y` kilit dosyasında 3 uyarı var
(hata değil; biri `zvariant_derive` bakımsız).

**Güvenli arayüz sağlam değil (kaynak okumasından, çalıştırılmadı).** `uiautomation` içinde güvenli koddan
tanımsız davranış üretilebiliyor: `SafeArray::from(*mut SAFEARRAY)` rastgele işaretçi kabul ediyor,
`get_element<T>` tür denetlemiyor, `Handle::free` herhangi bir tanıtıcıyı kapatabiliyor. Bunlar kullanılmazsa
sorun çıkmaz: tek bir dar sarmalayıcı modül yazılmalı. `xa11y` tarafında da elle `unsafe impl Send/Sync` var.
Ayrıca `uiautomation` fare/klavye taklidi özelliği kapatılınca derlenmiyor; `SendInput` kodu ikiliye girebilir,
sarmalayıcı onu dışarı açmamalı.

## Ölçümler

| Konu | Sonuç |
|---|---|
| Okuma, 46 öğe | Önbellekli tek istek 0,14–0,32 sn; öğe öğe gezme 0,2–0,4 sn |
| Okuma, 1286 öğe (250 satır tablo) | Önbellekli **1,7–3,2 sn**; öğe öğe **10–17 sn** (makine yüklüydü) |
| Şifre alanı, WinForms | `IsPassword` doğru, değer boş döndü |
| Şifre alanı, WPF | `IsPassword` doğru; değer hata veriyor; metin deseni **şifre uzunluğu kadar ● döndürdü** |
| Şifre sayılmayan gizli veri | "Şifreyi göster" benzeri düz kutu olduğu gibi okunuyor |
| Metin tamlığı | Çok satırlı kutuda 2000 satırdan yalnızca **ilk 4096 karakter**, kesildiği bildirilmiyor |
| Liste tamlığı | WPF listesinde 1000 öğeden **yalnızca görünen 9** tanesi; WinForms tabloda 250 satırın hepsi |
| Tablo hücresi | İçerik adda değil değerde ("Ad Satır 1" → `Kayit 2`) |
| Adlar | İki düğme de "Kaydet"; kimi metin kutusunun adı boş; sistem düğmeleri Türkçe (dile bağlı) |
| Kimlik (`AutomationId`) | WinForms/WPF'te işe yarıyor; liste öğeleri, hücreler ve pencere düğmelerinde çoğu boş |
| Bayat öğe | Formdan kaldırılan düğme: adı okunuyor, **basma "başarılı" dönüyor** |
| Basma, yazma, işaretleme | Çalıştı (6–90 ms), simge durumundayken de; **fare oynamadı** |
| Odak | **Her eylemde öndeki pencere değişti**; açık pencerede hedef öne geldi (WinForms ve WPF) |
| İletişim kutusu açan düğme | Basma çağrısı ~64 sn bloklandı, zaman aşımıyla döndü |
| Aynı anda okuma | Kutu açıkken başka süreçten okuma da ~64 sn bekledi; basan süreci öldürmek çözmedi |
| Takılan pencere (35 sn) | Okuma 35 sn **hiç dönmeden bekledi**; zaman aşımı yok |
| Okurken kapanan pencere | Öğe öğe gezme **hatasız yarım sonuç** verdi (1286 yerine 34 ya da 0) |
| Kapanmış pencere | Hata dönüyor (`0x80040201`); Windows'un hata iletisi yanıltıcı |
| Yönetici penceresi | Süreç belirteci `winsafe` ile `unsafe`'siz sorgulanıyor; erişilemeyen süreçte "Erişim engellendi" |

## Burada sınanamayanlar

- Tarayıcılar (adres, sayfa içeriği, web şifre alanları), Office / LibreOffice, gerçek kurum programları,
  Java ve eski özel çizimli uygulamalar, mağaza (UWP) uygulamaları, gerçek Not Defteri.
- Ekran okuyucuyla birlikte çalışma.
- Gerçek bir yönetici penceresi (UAC onayı gerekirdi). Yalnızca kendi süreçlerimiz ve `winlogon` sorgulandı.
- Temiz ve yavaş bir kurum bilgisayarı, uzak masaüstü, birden çok ekran.

## T7.2 – T7.4 için anlamı

**Mimari.** UIA işi ayrı, öldürülebilen bir yardımcı süreçte çalışsın; ana süreç süre sınırı koysun
(öneri: okuma 10 sn). Süreyi kütüphaneden ayarlamak `unsafe` ister. Öldürmek hedef pencereyi kurtarmaz.

**T7.2 (okuma)**
- Önbellekli tek istek kullanılsın; öğe sayısı, derinlik ve karakter sınırı olsun. Sınır tek istekte
  uygulanamadığı için dev pencerelerde süre sınırı tek korumadır.
- Önce `IsPassword` okunsun; bu öğelerde **hiçbir içerik özelliği ve deseni istenmesin** (önbelleğe
  değer eklemek dahil). Denetim sorgulanamıyorsa şifre sayılsın.
- Çıktı her zaman "eksik olabilir" desin (4096 sınırı, görünmeyen liste öğeleri). Okuma bitince pencerenin
  hâlâ açık olduğu denetlensin; kapandıysa sonuç atılsın.
- `IsPassword` yeterli güvence değildir: maskeleme her metne uygulanmalı ve kullanıcı uyarılmalı.

**T7.3 (izin ve yasaklar)**
- Uygulama, pencere başlığıyla değil süreç kimliğinden bulunan program yoluyla tanınsın.
- Yönetici denetimi: belirteç sorgulanamıyorsa ya da yükseltilmişse **yasak**.
- **İlk sürümde tarayıcılar tümden yasak olsun.** e-Devlet ve banka sayfasını güvenilir ayırmak sınanmadı.
  Bu, görevdeki "tarayıcıda belirli sayfalar yasak" tanımından daha dardır; karar insanındır.

**T7.4 (tıklama ve yazma)**
- "Odak çalmadan" sözü verilmesin; onay ekranı hedef pencerenin öne geleceğini söylesin.
- Onaydan sonra ağaç **yeniden okunsun**; hedef çalışma kimliği, ad, tür ve konumla ağaçta aranıp eşleşmezse
  eylem yapılmasın. Eski öğe nesnesine asla basılmasın.
- Ad tek başına hedef seçmeye yetmez; birden çok eşleşmede eylem yapılmasın.
- Zaman aşımı "belirsiz sonuç"tur: tekrar denenmesin, kullanıcıya pencereye bakması söylensin.
- "Fare hareketi veya Esc durdurur" UIA'dan gelmez; ayrıca tasarlanmalı ve sınanmalıdır.

## Riskler

- **Veri sızıntısı:** özel denetimler şifreyi şifre alanı olarak bildirmeyebilir.
- **Yanlış güven:** eksik okunan metne ya da sessizce "başarılı" dönen basmaya dayanan yanıtlar.
- **Donma:** bazı düğmeler hedefi ve okumayı yaklaşık bir dakika kilitliyor.
- **Bağımlılık:** `uiautomation` tek geliştiricili ve arayüzü sağlam değil; sarmalayıcı değiştirilebilir kalmalı.
- **Kapsam:** asıl hedef olan "dosyası olmayan kurum programları" denenmedi. T7.2'den önce en az bir gerçek
  örnekte salt okuma denemesi yapılmalı; ağaç boş geliyorsa faz o program için işe yaramaz.
