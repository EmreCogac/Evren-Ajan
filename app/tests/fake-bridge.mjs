/** A stand-in for the core. `fail.name` makes that command reject with a code. */
export function fakeBridge(state = {}) {
  const fake = {
    signedIn: false,
    accepted: false,
    version: 3,
    text: "Madde 1\r\nMadde 2",
    memory: { enabled: false, locked: false, explanation: "Hafıza kapalı." },
    masking: { enabled: true, locked: false, explanation: "Maskeleme açık." },
    policyProblem: null,
    remaining: 1234,
    models: [{ id: "m" }],
    records: [],
    skills: [],
    problems: [],
    preview: null,
    clipboard: false,
    hidden: [],
    notHiddenAlone: [],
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
        mode: "secure",
        masking: fake.masking,
        memory: fake.memory,
        policyProblem: fake.policyProblem,
      })),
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
        return {
          signedIn: fake.signedIn,
          mode: "secure",
          masking: fake.masking,
          memory: fake.memory,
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
  };
  return { bridge, calls, fail, fake, called: (name) => calls.filter(([called]) => called === name) };
}
