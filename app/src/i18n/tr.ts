/** Every text the user can see. Components take their words from here only. */
export const tr = {
  appName: "Evren Ajan",
  windowTitle: "Evren Ajan (gayriresmi)",
  unofficial:
    "Bu uygulama gayriresmidir, resmi değildir. Gönüllülerin hazırladığı açık kaynaklı ve ücretsiz bir çalışmadır; hiçbir kurumun veya EVREN platformunun ürünü değildir.",
  back: "Geri",
  cancel: "Vazgeç",

  start: {
    intro: "Masaüstü uygulaması henüz hazırlık aşamasında.",
    checking: "Uygulama kontrol ediliyor…",
    ready: (version: string) => `Uygulama çalışıyor. Sürüm: ${version}`,
    failed: "Uygulamanın bir parçası yanıt vermedi. Uygulamayı kapatıp yeniden açmayı dene.",
  },

  about: {
    open: "Hakkında",
    title: "Hakkında",
    purpose: "Evren Ajan; yazı, tablo ve belge işlerinde yapay zekâdan yardım alman için hazırlanıyor.",
    privacy: "Güvenli Modda yazdıkların ve dosyalarından alınan bilgiler yalnızca EVREN'e gönderilir.",
    free: "Ücret, abonelik, reklam ve kullanım takibi yoktur.",
    licence: "Kaynak kodu MIT lisansıyla herkese açıktır.",
  },

  signIn: {
    title: "Anahtarını ekle",
    intro: "EVREN portalından aldığın anahtarı buraya yapıştır. Anahtar bu bilgisayarın güvenli kasasında saklanır.",
    keyLabel: "EVREN anahtarı",
    keyHint: "evren_llm_ ile başlar.",
    save: "Anahtarı kaydet",
    saved: "Anahtarın kaydedildi.",
    remove: "Anahtarı sil",
    removeQuestion: "Anahtar bu bilgisayardan silinsin mi?",
  },

  terms: {
    title: "EVREN kullanım şartları",
    intro: "Devam etmek için şartları oku.",
    accept: "Şartları okudum ve kabul ediyorum.",
    submit: "Onayla ve devam et",
    later: "Şimdi değil",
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

  quota: {
    remaining: (tokens: number) => `Bugün kalan: ${tokens.toLocaleString("tr-TR")} belirteç`,
    unknown: "Bugün kalan kullanım hakkı henüz bilinmiyor.",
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
