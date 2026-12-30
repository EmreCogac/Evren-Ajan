/** A stand-in for the core. `fail.name` makes that command reject with a code. */
export function fakeBridge(state = {}) {
  const fake = {
    signedIn: false,
    accepted: false,
    version: 3,
    text: "Madde 1\r\nMadde 2",
    memory: { enabled: false, locked: false, explanation: "Hafıza kapalı." },
    masking: { enabled: true, locked: false, explanation: "Maskeleme açık." },
    history: { enabled: false, locked: false, explanation: "Geçmiş kapalı." },
    chats: [],
    current: null,
    unreadable: 0,
    opened: { turns: [], otherFolder: null, oldFormat: false },
    policyProblem: null,
    remaining: 1234,
    folder: null,
    picked: { name: "Belgeler", display: "Belgelerim/Belgeler" },
    undoable: null,
    models: [{ id: "m" }],
    chosen: null,
    records: [],
    skills: [],
    problems: [],
    preview: null,
    clipboard: false,
    hidden: [],
    notHiddenAlone: [],
    proxy: { needed: false, saved: false },
    mode: "secure",
    provider: null,
    providerModels: ["model-bir", "model-iki"],
    screen: {
      available: true,
      enabled: false,
      locked: false,
      explanation: "Ekran yardımcısı kapalı.",
      programs: [],
      nextChat: false,
    },
    windows: [],
    openMode: { available: false, locked: false, provider: false },
    ...state,
  };
  const calls = [];
  const fail = {};
  const run = (name, args, result) => {
    calls.push([name, ...args]);
    if (fail[name]) return Promise.reject({ code: fail[name], message: "ham ayrıntı" });
    return Promise.resolve(result?.());
  };
  const bridge = {
    appInfo: () => run("appInfo", [], () => ({ version: "1.2.3" })),
    status: () =>
      run("status", [], () => ({
        signedIn: fake.signedIn,
        mode: fake.mode,
        openMode: fake.openMode,
        masking: fake.masking,
        memory: fake.memory,
        history: fake.history,
        policyProblem: fake.policyProblem,
      })),
    openModeOn: (version) => run("openModeOn", [version], () => void (fake.mode = "open")),
    openModeOff: () =>
      run("openModeOff", [], () => {
        fake.mode = "secure";
        return fake.modeWarning ?? null;
      }),
    providerGet: () => run("providerGet", [], () => fake.provider),
    providerPreview: (address) =>
      run("providerPreview", [address], () => ({
        host: new URL(address).host,
        lookalike: new URL(address).host.includes("xn--"),
      })),
    providerTest: (form) => run("providerTest", [form], () => fake.providerModels),
    providerSave: (form, model) =>
      run("providerSave", [form, model], () => {
        const { kind, address, host } = form;
        fake.provider = { kind, address, host, lookalike: false, model, hasKey: true };
        fake.openMode = { ...fake.openMode, provider: fake.mode === "open" };
      }),
    providerDelete: () =>
      run("providerDelete", [], () => {
        fake.provider = null;
        fake.openMode = { ...fake.openMode, provider: false };
      }),
    keySave: (key) => run("keySave", [key], () => void (fake.signedIn = true)),
    termsGet: () =>
      run("termsGet", [], () => ({
        accepted: fake.accepted,
        version: fake.version,
        text: fake.accepted ? null : fake.text,
      })),
    termsAccept: (version) => run("termsAccept", [version], () => void (fake.accepted = true)),
    models: () => run("models", [], () => fake.models),
    quota: () => run("quota", [], () => ({ remainingTokens: fake.remaining })),
    portalAddress: null,
    keyDelete: () => run("keyDelete", [], () => void (fake.signedIn = false)),
    settingsSet: (changes) =>
      run("settingsSet", [changes], () => {
        if (changes.masking !== undefined) fake.masking = { ...fake.masking, enabled: changes.masking };
        if (changes.memory !== undefined) fake.memory = { ...fake.memory, enabled: changes.memory };
        if (changes.history !== undefined) fake.history = { ...fake.history, enabled: changes.history };
        return {
          signedIn: fake.signedIn,
          mode: fake.mode,
          openMode: fake.openMode,
          masking: fake.masking,
          memory: fake.memory,
          history: fake.history,
          policyProblem: fake.policyProblem,
        };
      }),
    portalOpen: () => run("portalOpen", []),
    clipboardKeyFind: () => run("clipboardKeyFind", [], () => ({ found: fake.clipboard })),
    clipboardKeySave: () => run("clipboardKeySave", [], () => void (fake.signedIn = true)),
    memoryList: () => run("memoryList", [], () => fake.records.map((record) => ({ ...record }))),
    memoryReplace: (id, text) =>
      run("memoryReplace", [id, text], () => void (fake.records = fake.records.map((r) => (r.id === id ? { ...r, text } : r)))),
    memoryDelete: (id) => run("memoryDelete", [id], () => void (fake.records = fake.records.filter((r) => r.id !== id))),
    memoryClear: () => run("memoryClear", [], () => void (fake.records = [])),
    skills: () => run("skills", [], () => ({ skills: fake.skills, problems: fake.problems })),
    skillPick: () => run("skillPick", [], () => fake.preview),
    skillAdd: (name) =>
      run("skillAdd", [name], () => {
        const { description, ignoredFields } = fake.preview;
        fake.skills = [...fake.skills, { name, description, source: "user", ignoredFields }];
      }),
    skillRemove: (name) => run("skillRemove", [name], () => void (fake.skills = fake.skills.filter((s) => s.name !== name))),
    hideList: () => run("hideList", [], () => ({ entries: [...fake.hidden], active: fake.masking.enabled })),
    hideAdd: (entry) =>
      run("hideAdd", [entry], () => {
        if (!fake.hidden.includes(entry)) fake.hidden.push(entry);
        return { notHiddenAlone: fake.notHiddenAlone };
      }),
    hideRemove: (entry) => run("hideRemove", [entry], () => void (fake.hidden = fake.hidden.filter((e) => e !== entry))),
    proxyStatus: () => run("proxyStatus", [], () => ({ ...fake.proxy })),
    proxySave: (username, password) =>
      run("proxySave", [username, password], () => void (fake.proxy = { ...fake.proxy, saved: true })),
    proxyDelete: () => run("proxyDelete", [], () => void (fake.proxy = { ...fake.proxy, saved: false })),
    screenStatus: () => run("screenStatus", [], () => ({ ...fake.screen })),
    screenSet: (on) => run("screenSet", [on], () => (fake.screen = { ...fake.screen, enabled: on })),
    screenWindowList: () => run("screenWindowList", [], () => fake.windows),
    screenAdd: (id) =>
      run("screenAdd", [id], () => {
        const { program } = fake.windows.find((w) => w.id === id);
        const added = { id, name: program, path: `C:\\Program Files\\x\\${program}` };
        return (fake.screen = { ...fake.screen, programs: [...fake.screen.programs, added] });
      }),
    screenPick: () => run("screenPick", [], () => null),
    screenRemove: (id) =>
      run("screenRemove", [id], () => (fake.screen = { ...fake.screen, programs: fake.screen.programs.filter((p) => p.id !== id) })),
  };
  // Chat part. A send stays open until the test ends it.
  const sends = [];
  let dropListener = () => {};
  Object.assign(bridge, {
    modelChoice: () =>
      run("modelChoice", [], () => ({
        chosen: fake.chosen,
        automatic: fake.models[0]?.id ?? null,
        models: fake.models.map((model) => ({ ...model })),
      })),
    modelSet: (id) => run("modelSet", [id], () => void (fake.chosen = id)),
    folder: () => run("folder", [], () => fake.folder),
    folderPick: () => run("folderPick", [], () => (fake.folder = fake.picked)),
    drops: (listener) => run("drops", [], () => void (dropListener = listener)),
    dropAccept: () => run("dropAccept", [], () => (fake.folder = fake.picked)),
    chatSend: (text, listener) => {
      calls.push(["chatSend", text]);
      if (fail.chatSend) return Promise.reject({ code: fail.chatSend, message: "ham ayrıntı" });
      return new Promise((resolve, reject) => sends.push({ text, send: listener, resolve, reject }));
    },
    chatStop: () => run("chatStop", [], () => fake.stopNotice ?? null),
    chatNew: () => run("chatNew", []),
    approvalAnswer: (id, allow) => run("approvalAnswer", [id, allow]),
    undoPeek: () => run("undoPeek", [], () => (fake.undoable ? { target: fake.undoable } : null)),
    undo: () =>
      run("undo", [], () => {
        const target = fake.undoable;
        fake.undoable = null;
        return { target };
      }),
    chatList: () =>
      run("chatList", [], () => ({ chats: [...fake.chats], current: fake.current, unreadable: fake.unreadable })),
    chatOpen: (id) =>
      run("chatOpen", [id], () => {
        fake.current = id;
        return fake.opened;
      }),
    chatDelete: (id) =>
      run("chatDelete", [id], () => {
        const wasCurrent = fake.current === id;
        if (wasCurrent) fake.current = null;
        fake.chats = fake.chats.filter((chat) => chat.id !== id);
        return { wasCurrent };
      }),
    chatForget: () =>
      run("chatForget", [], () => {
        fake.chats = [];
        fake.current = null;
      }),
    linkOpen: (url) => run("linkOpen", [url]),
  });

  const drop = (value) => dropListener(value);
  return { bridge, sends, drop, calls, fail, fake, called: (name) => calls.filter(([called]) => called === name) };
}
