// CodexBar регистрирует провайдер при загрузке скрипта. В Node нужен тот же одноразовый вход.
import assert from "node:assert/strict";

export let plugin;
assert(!("defineProvider" in globalThis));
globalThis.defineProvider = (provider) => {
  delete globalThis.defineProvider;
  plugin = provider;
};
