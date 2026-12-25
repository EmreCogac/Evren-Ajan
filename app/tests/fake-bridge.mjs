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
    folder: null,
    picked: { name: "Belgeler", display: "Belgelerim/Belgeler" },
    undoable: null,
    saved: [],
    models: [{ id: "m" }],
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
    setMemory: (enabled) => run("setMemory", [enabled], () => void (fake.memory = { ...fake.memory, enabled })),
  };
  // Chat part. A send stays open until the test ends it.
  const sends = [];
  let dropListener = () => {};
  Object.assign(bridge, {
    folder: () => run("folder", [], () => fake.folder),
    folderPick: () => run("folderPick", [], () => (fake.folder = fake.picked)),
    drops: (listener) => run("drops", [], () => void (dropListener = listener)),
    dropAccept: () => run("dropAccept", [], () => (fake.folder = fake.picked)),
    chatSend: (text, listener) => {
      calls.push(["chatSend", text]);
      if (fail.chatSend) return Promise.reject({ code: fail.chatSend, message: "ham ayrıntı" });
      return new Promise((resolve, reject) => sends.push({ text, send: listener, resolve, reject }));
    },
    chatStop: () => run("chatStop", []),
    approvalAnswer: (id, allow) => run("approvalAnswer", [id, allow]),
    undoPeek: () => run("undoPeek", [], () => (fake.undoable ? { target: fake.undoable } : null)),
    undo: () =>
      run("undo", [], () => {
        const target = fake.undoable;
        fake.undoable = null;
        return { target };
      }),
    chatKeep: () => run("chatKeep", []),
    chatContinue: () => run("chatContinue", [], () => fake.saved),
    chatForget: () => run("chatForget", []),
    linkOpen: (url) => run("linkOpen", [url]),
  });

  const drop = (value) => dropListener(value);
  return { bridge, sends, drop, calls, fail, fake, called: (name) => calls.filter(([called]) => called === name) };
}
