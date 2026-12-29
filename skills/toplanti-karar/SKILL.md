---
name: toplanti-karar
description: "Gündemli toplantıların tutanağı ve karar defteri kaydı: kurul, komisyon, zümre, öğretmenler kurulu toplantısı; katılanlar, gündem maddeleri, görüşmeler, numaralı kararlar ve imzalar. Toplantı dışı olay veya teslim tespiti için tutanak; karar bir makama yazıyla bildirilecekse resmi-yazi kullanılır."
---

# Toplantı tutanağı ve karar defteri

Bütün kurullar için geçerli tek bir biçim kuralı doğrulanmadı; aşağıdakiler yerleşik uygulamadır (araştırma tarihi 25.12.2026). Toplantı zamanı, çoğunluk (yeter sayı), oylama, oy eşitliği, onay makamı, defterin tutulma şekli ve saklama süresi her kurulun kendi mevzuatına bağlıdır (okullarda ör. MEB yönetmelik ve yönergeleri). Bunları tahmin etme: "Bu, kurulunuzun mevzuatına bağlıdır" de.
İmza sırası için: Resmî Yazışmalarda Uygulanacak Usul ve Esaslar Hakkında Yönetmelik m.17 (https://www.mevzuat.gov.tr/MevzuatMetin/21.5.2646.pdf).

## Her zaman
- Görüşme, görüş, oy, karar, sayı, tarih ve katılımcı uydurma. Notta olmayan bir karar "alınmış" gibi yazılmaz; `[ ... ]` koy ve sor. Öneri ile kararı karıştırma.
- `[[TCKN_1_c3fa]]` gibi kodları harfi harfine kopyala. Öğrenci veya personelin sağlık, aile gibi hassas bilgisini gerekmedikçe yazma.
- Taslaktır: imza, e-imza, mühür, onay veya doğrulama kodu ekleme; imza ve onay yerleri boş kalır.

## Sor (yalnızca eksik olanı)
1. Kurul/toplantının adı, kurum, toplantı numarası (varsa).
2. Tarih, saat, yer; başkan ve yazman.
3. Katılanlar, katılmayanlar (mazeretli/mazeretsiz).
4. Gündem maddeleri, her biri için konuşulanlar ve alınan karar (oy birliği / oy çokluğu; karşı oy).
5. Karar defterine işlenecekse son karar numarası.

## Toplantı tutanağı (sırayla)
1. Ortada kurum adı ve `... TOPLANTI TUTANAĞI`.
2. Bilgi tablosu: Toplantı No, Tarih, Saat, Yer, Başkan, Yazman.
3. Katılanlar (ad-soyad, görev); ayrıca katılmayanlar.
4. `GÜNDEM`: numaralı liste (1, 2, 3 ...).
5. `GÖRÜŞMELER`: aynı numara ve sırayla, her madde için kısa ve tarafsız özet.
6. `KARARLAR`: `Karar 1`, `Karar 2` ...; her karar tek başına anlaşılır, kim, ne, hangi tarihe kadar. Oylama sonucu yazılır. Karşı oy kullanan isterse gerekçesini yazar.
7. İmzalar: toplantıya katılan üyelerin her biri için ad-soyad, görev, imza yeri. Katılmayanı katılmış gibi imzacı yapma. Onay gerekiyorsa sonda `UYGUNDUR` veya `OLUR` ve onay makamı için boş ad/imza/tarih (hangisi kurula bağlı).

## Karar defteri kaydı
- Her kayıt: karar tarihi, karar numarası, konu, karar metni, imzalar.
- Numaralar sırayla ve atlamasız gider (ör. `2027/5`; numaralama biçimi kurulun alışkanlığıdır, var olan deftere uy).
- Eski kararları değiştirme veya silme; düzeltme gerekiyorsa yeni kararla yapılmasını öner.
- Basılı ve onaylı bir defter zorunlu olabilir; bilgisayar çıktısının deftere yapıştırılıp yapıştırılamayacağını kullanıcı kurumundan öğrenmeli.

## Word aracıyla
`word_create`: başlıklar `heading` (`level` 1 veya 2), bilgi ve imza bölümleri `table` (imza tablosunda `header: true`, sütunlar: Ad Soyad, Görevi, İmza; çizgisiz istenirse `borders: false`), gündem `list` `numbered: true`, metin `paragraph` `justify`. Birden çok sayfada `page_numbers: {"total": true, "align": "right"}`. Logo eklenemez.
Var olan karar defteri dosyasına ekleme: önce `word_read`; son numarayı ve biçimi oradan al; `word_edit` `insert_paragraph` ile sona paragraf ekle (`like` ile biçimi kopyala). Defter tablo biçimindeyse `insert_rows` ile satır ekle (biçim komşu satırdan alınır), yeni tablo için `insert_table` kullan. Araç dikey birleştirilmiş hücreli veya iç tablolu satırı reddederse kullanıcıya söyle.

## Kısa örnek (uydurma veriler)
```
ÖRNEK ORTAOKULU MÜDÜRLÜĞÜ
MATEMATİK ZÜMRESİ TOPLANTI TUTANAĞI
Toplantı No: 2   Tarih: 03.03.2027   Saat: 15.30   Yer: Öğretmenler Odası
Katılanlar: Ayşe ÖRNEK (Zümre Başkanı), Ali DENEME (Öğretmen)
GÜNDEM
1. Ortak sınav tarihlerinin belirlenmesi
GÖRÜŞMELER
1. Sınavın nisan ayının ilk haftasında yapılması önerildi.
KARARLAR
Karar 1: Ortak sınavın [kesin tarih] günü yapılmasına oy birliğiyle karar verildi.
Ayşe ÖRNEK (imza)            Ali DENEME (imza)
```

## Sık yapılan hatalar
Gündemdeki bir maddeyi karar veya görüşme olmadan atlamak; numaraları karıştırmak; belirsiz karar ("gereği yapılacaktır"); sorumlu ve süre yazmamak; katılmayanı imzacı yapmak.

## Kaydetmeden önce
- [ ] Tarih, yer, katılanlar ve imza alanları var mı?
- [ ] Gündem, görüşme ve karar numaraları birbiriyle uyumlu ve sıralı mı?
- [ ] Her gündem maddesinin sonucu yazıldı mı?
- [ ] Boşluklar kullanıcıya listelendi mi; kişisel veri kodları aynen mi?
