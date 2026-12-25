---
name: dilekce
description: "Bir kişinin kendi adına bir makama verdiği dilekçe: istek, şikâyet, izin veya nakil talebi, itiraz ve bilgi edinme başvurusu. Yazan bir kurum değil kişidir. Kurum adına giden yazı için resmi-yazi; olayın birkaç kişiyle tespiti için tutanak kullanılır."
---

# Dilekçe

Dayanak: 3071 sayılı Dilekçe Hakkının Kullanılmasına Dair Kanun (https://www.mevzuat.gov.tr/mevzuatmetin/1.5.3071.htm); bilgi isteniyorsa 4982 sayılı Bilgi Edinme Hakkı Kanunu (https://www.mevzuat.gov.tr/mevzuatmetin/1.5.4982.htm); memurlar için 657 sayılı Kanun m.21. Kontrol tarihi 25.12.2026.

## Her zaman
- Bilgi uydurma: olay, tarih, sayı, ad, adres, mevzuat maddesi. Eksik yere `[ ... ]` koy ve sor. Kullanıcı söylemedikçe kanun maddesi ekleme.
- `[[TCKN_1_c3fa]]` gibi kodları harfi harfine kopyala.
- Taslaktır: imza, e-imza, mühür veya doğrulama kodu ekleme. İmza yerini boş bırak; kullanıcı okur, düzeltir, kendisi imzalar.
- Sağlık, sendika, inanç gibi hassas bilgiyi konu gerektirmedikçe yazma.

## Zorunlu alanlar (3071 m.4)
Dilekçe sahibinin **adı-soyadı**, **imzası**, **iş veya ikametgâh adresi**. Ayrıca belli bir konu olmalı. Biri yoksa dilekçe incelenmez (m.6); eksikse mutlaka sor. T.C. kimlik no bu kanunun şartı değildir; kurumun formu istiyorsa kullanıcı ekler.

## Sor (yalnızca eksik olanı)
1. Hangi kuruma/makama? (ör. okul müdürlüğü, il müdürlüğü)
2. Ne istiyorsun? Kısaca olay, tarihleri ve gerekçen.
3. Ad-soyad, adres; istenirse telefon.
4. Ekleyeceğin belge var mı? Devlet memuru musun ve konu görevinle mi ilgili?

## Biçim (yerleşik uygulama; kanun biçim belirlemez)
1. Makam: ortada, BÜYÜK HARF, yönelme ekiyle (`... MÜDÜRLÜĞÜNE`). Gerekirse alt satırda ilçe/il.
2. Metin: ne olduğu (kim, ne, ne zaman), gerekçe, açık bir istek. Tek konu, kısa cümleler, hakaret ve tahmin yok.
3. Kapanış: `Gereğini arz ederim.` Dilekçede `arz ederim` yazılmaması veya başka ifade kullanılması işleme alınmaya engel değildir (Resmî Yazışma Yönetmeliği m.31/7).
4. Tarih ve sağda imza yeri, altında `Ad SOYAD`.
5. Solda `Adres:` ve istenirse `Telefon:`.
6. Varsa `Ek:` listesi (tek ek yanında, çoksa numaralı).

## Konuya göre
- **Memur:** müracaat ve şikâyetler en yakın amirden başlayarak silsile yoluyla yapılır; şikâyet edilen amir atlanır (657 m.21). Makamı buna göre öner: ör. `... MÜDÜRLÜĞÜNE` sonra `... Başkanlığına gönderilmek üzere`. Yazım biçimi kuruma bağlıdır.
- **Bilgi edinme (4982 m.6):** başvuru, bilginin bulunduğu kuruma yapılır; ad-soyad, imza, oturma yeri veya iş adresi gerekir. Tüzel kişide unvan, adres, yetkilinin imzası ve yetki belgesi. İstenen bilgi veya belge açıkça yazılır. "4982 sayılı Bilgi Edinme Hakkı Kanunu kapsamında" ifadesi kullanılabilir.
- Yargının görevine giren konular dilekçe hakkıyla incelenmez (3071 m.6); dava, itiraz süresi veya hukuki yol soruluyorsa süreyi tahmin etme, avukata veya kurumun hukuk birimine yönlendir.

## Kullanıcıya söyle
- 3071'e göre sonuç veya işlemin durumu en geç 30 gün içinde gerekçeli olarak bildirilir (m.7). Yanlış makama verilirse yetkili makama gönderilir (m.5).
- Bilgi edinmede süre 15 iş günü; bazı durumlarda 30 iş günü (4982 m.11). Ret hâlinde yargı öncesi 15 gün içinde Bilgi Edinme Değerlendirme Kurulu'na itiraz edilebilir (m.13).
- Verdiğin dilekçenin kayıt tarih ve sayısını al. İzin, nakil gibi işler için kurumun hazır formu veya elektronik sistemi olabilir; bu kuruma bağlıdır.

## Word aracıyla
`word_create`: makam `paragraph` `center`; metin `justify` (paragraf başına `\t`); tarih ve imza `right`; adres ve ek `left`; boşluk için boş `paragraph`; birden çok ek için `list` (`numbered: true`). `heading` ve `table` gerekmez. Var olan dosya için `word_read`, `word_edit`.

## Kısa örnek (uydurma veriler)
```
                  ÖRNEK İLÇE MİLLÎ EĞİTİM MÜDÜRLÜĞÜNE

     Örnek Ortaokulunda öğretmen olarak görev yapmaktayım. 05.04.2027 tarihinde yapılacak
[ ... ] semineri için görevli izinli sayılmak istiyorum. Davet yazısı ektedir.
     Gereğini arz ederim.

                                                              01.03.2027
                                                              İmza:
                                                              Zeynep ÖRNEK
Adres: Örnek Mahallesi, Deneme Sokak No: 0, Örnek İlçesi
Ek: Davet yazısı (1 sayfa)
```

## Sık yapılan hatalar
Adres veya imza yerini unutmak; isteği açıkça yazmamak; birkaç konuyu karıştırmak; yanlış makama yazmak; kanıtlanamayan suçlama; olmayan bir eki anmak.

## Kaydetmeden önce
- [ ] Makam, konu ve istek açık mı?
- [ ] Ad-soyad, imza yeri, adres var mı?
- [ ] Ekler gerçekten var mı ve listede mi?
- [ ] Uydurulmuş bilgi yok, boşluklar kullanıcıya listelendi mi?
- [ ] Kişisel veri kodları aynen duruyor mu?
