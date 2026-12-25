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
  return { bridge, calls, fail, fake, called: (name) => calls.filter(([called]) => called === name) };
}
