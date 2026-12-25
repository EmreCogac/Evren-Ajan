/** Every text the user can see. Components take their words from here only. */
export const tr = {
  appName: "Evren Ajan",
  windowTitle: "Evren Ajan (gayriresmi)",
  unofficial:
    "Bu uygulama gayriresmidir, resmi değildir. Gönüllülerin hazırladığı açık kaynaklı ve ücretsiz bir çalışmadır; hiçbir kurumun veya EVREN platformunun ürünü değildir.",
  back: "Geri",
  cancel: "Vazgeç",

  start: {
    opening: "Açılıyor…",
    ready: (version: string) => `Uygulama çalışıyor. Sürüm: ${version}`,
    failed: "Uygulamanın bir parçası yanıt vermedi. Uygulamayı kapatıp yeniden açmayı dene.",
    done: "Kurulum tamam. Sohbet ekranı henüz hazırlık aşamasında.",
    chat: "Sohbet",
    changeKey: "Anahtarı değiştir",
  },

  about: {
    open: "Hakkında",
    title: "Hakkında",
    purpose: "Evren Ajan; yazı, tablo ve belge işlerinde yapay zekâdan yardım alman için hazırlanıyor.",
    privacy: "Güvenli Modda yazdıkların ve dosyalarından alınan bilgiler yalnızca EVREN'e gönderilir.",
    free: "Ücret, abonelik, reklam ve kullanım takibi yoktur.",
    licence: "Kaynak kodu MIT lisansıyla herkese açıktır.",
  },

  wizard: {
    progress: (step: number, total: number) => `Adım ${step} / ${total}`,
    next: "Devam et",
    stuck: "Takıldım",
    welcome: {
      title: "Hoş geldin",
      does: "Evren Ajan; yazışma, tutanak, dilekçe, tablo ve belge işlerinde yapay zekâdan yardım alman için hazırlanıyor. Önce birkaç kısa adımda kurulumu yapalım.",
      leaves: "Bilgisayarından ne çıkar?",
      items: [
        "Güvenli Modda yazdıkların ve dosyalarından alınan bilgiler yalnızca EVREN'e gönderilir.",
        "Ücret, reklam ve kullanım takibi yoktur.",
        "Anahtarın bu bilgisayarın güvenli kasasında saklanır.",
      ],
      start: "Başla",
      picture: "Bir bilgisayar ve oradan yalnızca EVREN'e giden bir çizgi.",
      help: "Burada hiçbir şey göndermiyorsun. Başla düğmesine basınca anahtarın nasıl alınacağını adım adım göstereceğiz. Kurumunun kuralları varsa önce BT birimine sorabilirsin.",
    },
    getKey: {
      title: "EVREN'den anahtar al",
      intro: "Anahtar, programın senin adına EVREN'i kullanmasını sağlayan uzun bir yazıdır. Şöyle alınır:",
      steps: [
        "İnternet tarayıcını aç ve EVREN portalına gir.",
        "Portalda e-Devlet ile giriş yap. Bu işlem yalnızca tarayıcıda olur.",
        "Portalda yeni bir API anahtarı oluştur. Anahtar evren_llm_ ile başlar.",
        "Anahtarı kopyala ve bu pencereye dön.",
      ],
      never: "Bu program e-Devlet şifreni, kimlik bilgini veya çerezlerini hiçbir zaman istemez.",
      address: "Portal adresi (seçip kopyalayabilirsin):",
      noAddress: "Portalın adresini kurumundan, BT biriminden veya EVREN'in duyurularından öğren.",
      done: "Anahtarım hazır",
      picture: "Bir tarayıcı penceresi ve içinde bir anahtar.",
      help: "Portalı bulamıyorsan veya anahtar oluşturamıyorsan BT birimine ya da amirine sor. Anahtarı kimseyle paylaşma ve e-posta ile gönderme.",
    },
    paste: {
      title: "Anahtarını yapıştır",
      intro: "Kopyaladığın anahtarı aşağıdaki kutuya yapıştır (Ctrl ve V tuşları).",
      label: "EVREN anahtarı",
      hint: "evren_llm_ ile başlar. evren_plt_ ile başlayan anahtar burada çalışmaz.",
      show: "Anahtarı göster",
      hide: "Anahtarı gizle",
      save: "Anahtarı kaydet",
      saving: "Anahtar kaydediliyor…",
      empty: "Önce anahtarını kutuya yapıştır.",
      saved: "Bu bilgisayarda kayıtlı bir anahtar var. Yenisini yazmak istemiyorsan onunla devam edebilirsin.",
      keep: "Kayıtlı anahtarla devam et",
      picture: "Noktalarla gizlenmiş bir yazı içeren bir kutu ve bir kilit.",
      help: "Yapıştırma için kutuya tıklayıp Ctrl tuşuna basılı tutarak V tuşuna bas. Anahtar gizli görünür; kontrol etmek istersen Anahtarı göster düğmesini kullan. Sorun olursa portaldan yeni bir anahtar oluşturabilirsin.",
    },
    memory: {
      title: "Hafıza (isteğe bağlı)",
      intro: "Hafızayı açarsan ajan, sonraki sohbetlerde işine yarayacak kısa notlar tutabilir (örneğin yazı üslubun veya sık yaptığın işler).",
      stored: "Notlar bu bilgisayarda şifreli saklanır. Ajan bir notu kullandığında, o bilgi EVREN'e gönderilir.",
      default: "Hafıza kapalı olarak başlar; açmak zorunda değilsin.",
      enable: "Hafızayı aç",
      skip: "Şimdilik geç",
      picture: "Üzerinde birkaç satır yazı bulunan bir defter.",
      help: "Emin değilsen geç. Hafıza kapalıyken program her sohbete sıfırdan başlar.",
    },
    finish: {
      title: "Bağlantıyı deneyelim",
      testing: "EVREN'e bağlanılıyor…",
      works: "Bağlantı çalışıyor. Kurulum tamam.",
      noModels: "Bağlantı kuruldu ama kullanabileceğin bir model görünmüyor. BT birimine bildir.",
      again: "Yeniden dene",
      open: "Programı aç",
      picture: "Bilgisayar ile EVREN arasında onay işareti olan bir bağlantı.",
      help: "Bağlantı kurulamıyorsa internetini kontrol et. Kurumun ağı EVREN'i engelliyorsa BT birimine bildir.",
    },
  },

  terms: {
    title: "EVREN kullanım şartları",
    intro: "Devam etmek için şartları oku. Metin uzunsa kutunun içinde aşağı kaydır.",
    loading: "Şartlar getiriliyor…",
    region: "Kullanım şartlarının metni",
    accept: "Şartları okudum ve kabul ediyorum.",
    needed: "Devam etmek için önce kutuyu işaretlemen gerekiyor.",
    submit: "Onayla ve devam et",
    sending: "Onayın gönderiliyor…",
    changed: "Kullanım şartları değişti. Yeni metni okuyup yeniden onayla.",
    already: "Kullanım şartlarını daha önce onayladın.",
    picture: "Üzerinde onay kutusu olan bir belge.",
    help: "Metni yukarıdaki kutudan okuyabilirsin. Kabul etmek istemiyorsan programı kapatman yeterli; onayın olmadan hiçbir şey gönderilmez.",
  },

  connection: {
    title: "Bağlantı sorunu",
    retry: "Tekrar dene",
    retrying: "Tekrar deneniyor…",
    stillFailing: "Bağlantı yine kurulamadı.",
    changeKey: "Anahtarı değiştir",
    addKey: "Anahtar ekle",
    readTerms: "Şartları oku",
    messages: {
      offline:
        "EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. Sorun sürerse BT birimine veya amirine bildir.",
      not_signed_in: "Henüz bir anahtar eklemedin. Devam etmek için anahtarını ekle.",
      key_rejected: "EVREN bu anahtarı kabul etmedi. Anahtarını kontrol et; gerekirse portaldan yenisini al.",
      wrong_key_type:
        "Bu tür anahtar (evren_plt_) burada çalışmaz. evren_llm_ ile başlayan anahtarı kullan.",
      invalid_key: "Anahtar eksik ya da hatalı görünüyor. Portaldan yeniden kopyalayıp yapıştır.",
      key_store:
        "Anahtar bilgisayarın güvenli kasasında işlenemedi. Tekrar dene; sorun sürerse BT birimine bildir.",
      terms_required: "Devam etmeden önce EVREN kullanım şartlarını okuyup onaylaman gerekiyor.",
      no_credit: "Kredin bitmiş görünüyor. EVREN portalındaki Kredi Merkezi'ne bak, sonra tekrar dene.",
      busy: "EVREN şu anda yoğun. Biraz bekleyip tekrar dene.",
      policy: "Güvenlik ayarları bu işleme izin vermiyor. BT birimine bildir.",
      unexpected: "Beklenmeyen bir sorun oldu. Tekrar dene; sorun sürerse BT birimine bildir.",
    },
  },

  status: {
    label: "Durum",
    badge: "Güvenli Mod açık",
    about: "Güvenli Modda yazdıkların ve dosyalarından alınan bilgiler yalnızca EVREN'e gider. Bu bir düğme değildir; buradan kapatılamaz.",
    remaining: (tokens: number) => `Bugün kalan kullanım hakkın: ${tokens.toLocaleString("tr-TR")} belirteç (kelime parçası)`,
  },

  switches: {
    masking: "Kişisel verileri gizle",
    memory: "Hafıza",
    on: "Açık",
    off: "Kapalı",
    locked: "Bu ayarı yönetici belirlemiş; değiştirilemez.",
  },

  approval: {
    title: "Bu işleme izin veriyor musun?",
    target: "Dosya",
    change: "Yapılacak değişiklik",
    allow: "İzin ver",
    deny: "Reddet",
  },

  link: {
    title: "Bağlantı açılsın mı?",
    warning: "Bu adresi tanımıyorsan açma.",
    site: (host: string) => `Gidilecek site: ${host}`,
    address: "Tam adres",
    written: "Yazıldığı hali",
    deceptive: "Dikkat: bu adres yanıltıcı olabilir. İçinde görünmeyen, benzer görünen ya da gizlenmiş bölümler var.",
    open: "Tarayıcıda aç",
  },

  markdown: {
    image: (description: string) => (description ? `[Görsel gösterilmedi: ${description}]` : "[Görsel gösterilmedi]"),
  },
};
