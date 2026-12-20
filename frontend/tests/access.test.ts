import { IDBFactory, IDBObjectStore } from "fake-indexeddb";
import { beforeEach, expect, test, vi } from "vitest";
import { Access } from "../src/access";

beforeEach(() => {
  vi.unstubAllGlobals();
  vi.stubGlobal("indexedDB", new IDBFactory());
});
test("the Mac window never opens the WebCrypto key store, including on restart and self-revocation", async () => {
  const open = vi.spyOn(indexedDB, "open");
  let paired = false;
  const key = { publicKey: "B" + "a".repeat(86), temporary: false };
  const postMessage = vi.fn(async (command: string | object) => {
    if (command === "login") return paired ? key : null;
    if (command === "enroll") return key;
    if (command === "forget") {
      paired = false;
      return null;
    }
    return "signed";
  });
  vi.stubGlobal("webkit", { messageHandlers: { hermesIdentity: { postMessage } } });
  const purposes: string[] = [];
  const display = vi.fn();
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    const body = JSON.parse(String(init.body));
    if (path.endsWith("/challenge")) {
      expect(body.publicKey).toBe(key.publicKey);
      purposes.push(body.purpose);
      return Response.json({ id: "nonce", challenge: "AQID", phrase: paired ? "" : "match" });
    }
    if (path.endsWith("/revoke")) return Response.json({ revoked: true });
    expect(body).toEqual({ id: "nonce", signature: "signed" });
    paired = true;
    return Response.json({ token: "synthetic", deviceId: "desktop", expiresIn: 60 });
  });
  const app = new Access(() => {});
  expect(await app.login()).toBe(false);
  expect(open).not.toHaveBeenCalled();
  expect(await app.enroll(display)).toBe(true);
  const restarted = new Access(() => {});
  expect(await restarted.login()).toBe(true);
  expect(purposes).toEqual(["enroll", "login"]);
  expect(display).toHaveBeenCalledExactlyOnceWith("match");
  expect(postMessage).toHaveBeenCalledWith({ purpose: "login", id: "nonce", challenge: "AQID", phrase: "" });
  await restarted.revoke("desktop");
  expect(postMessage).toHaveBeenCalledWith("forget");
  expect(await restarted.login()).toBe(false);
  expect(open).not.toHaveBeenCalled();
});

test("synthetic device: explicit enrollment proves possession over decoded bytes, then silent login reuses the same key", async () => {
  const nonce = crypto.getRandomValues(new Uint8Array(32));
  const purposes: string[] = [];
  let pub = "";
  let phrase = "";
  const fetcher = vi.fn(async (path: string, init: RequestInit) => {
    expect(init.mode).toBe("same-origin");
    expect(init.redirect).toBe("error");
    expect(init.referrerPolicy).toBe("same-origin");
    expect(init.referrer).toBe("/");
    const body = JSON.parse(String(init.body));
    if (path === "/api/v2/access/challenge") {
      purposes.push(body.purpose);
      pub ||= body.publicKey;
      expect(body.publicKey).toBe(pub);
      expect(pub).toMatch(/^B[A-Za-z0-9_-]{86}$/);
      return Response.json({
        id: "id",
        challenge: Buffer.from(nonce).toString("base64url"),
        phrase: body.purpose === "enroll" ? "two words" : "",
      });
    }
    expect(path).toBe("/api/v2/access/finish");
    expect(body.id).toBe("id");
    if (purposes.at(-1) === "enroll") expect(phrase).toBe("two words");
    const key = await crypto.subtle.importKey(
      "raw",
      Buffer.from(pub, "base64url"),
      { name: "ECDSA", namedCurve: "P-256" },
      false,
      ["verify"],
    );
    expect(
      await crypto.subtle.verify(
        { name: "ECDSA", hash: "SHA-256" },
        key,
        Buffer.from(body.signature, "base64url"),
        nonce,
      ),
    ).toBe(true);
    return Response.json({
      token: "synthetic",
      deviceId: "browser",
      expiresIn: 60,
    });
  });
  vi.stubGlobal("fetch", fetcher);
  const client = new Access(() => {});
  expect(await client.login()).toBe(false);
  expect(fetcher).not.toHaveBeenCalled();
  await client.enroll((p) => (phrase = p));
  expect(client.device).toBe("browser");
  expect(await new Access(() => {}).login()).toBe(true);
  expect(purposes).toEqual(["enroll", "login"]);
});
test("a non-persistable WebKit key still requires approval and is confined to this window", async () => {
  const purposes: string[] = [];
  let allowed = false;
  let pub = "";
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    if (path.endsWith("/challenge")) {
      const request = JSON.parse(String(init.body));
      pub ||= request.publicKey;
      expect(request.publicKey).toBe(pub);
      purposes.push(request.purpose);
      return Response.json({ id: "i", challenge: "AQID", phrase: "match" });
    }
    if (!allowed) return new Response(null, { status: 403 });
    if (path.endsWith("/revoke")) return Response.json({ revoked: true });
    return Response.json({ token: "synthetic", deviceId: "temp", expiresIn: 60 });
  });
  const add = vi.spyOn(IDBObjectStore.prototype, "add").mockImplementation(() => {
    throw new DOMException("Key cannot be cloned", "DataCloneError");
  });
  try {
    const api = new Access(() => {});
    const show = vi.fn();
    await expect(api.enroll(show)).rejects.toMatchObject({ status: 403 });
    expect(show).toHaveBeenCalledWith("match");
    expect(api.device).toBeUndefined();
    expect(api.temporary).toBe(true);
    allowed = true;
    expect(await api.enroll(show)).toBe(true);
    expect(await api.login()).toBe(true);
    expect(await new Access(() => {}).login()).toBe(false);
    expect(purposes).toEqual(["enroll", "enroll", "login"]);
    expect(add).toHaveBeenCalledTimes(1);
    expect(add.mock.calls[0][0].privateKey.extractable).toBe(false);
    await api.revoke("temp");
    expect(api.temporary).toBe(false);
    expect(await api.login()).toBe(false);
  } finally {
    add.mockRestore();
  }
});
test("synthetic restart: concurrent reads renew once; a rejected settings write is never replayed; revoke forgets this profile", async () => {
  let logins = 0,
    writes = 0,
    revoked = false;
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    if (path.endsWith("/challenge")) {
      const purpose = JSON.parse(String(init.body)).purpose;
      expect(purpose).toBe(logins === 0 ? "enroll" : "login");
      logins++;
      return Response.json({
        id: "i",
        challenge: "AQID",
        phrase: purpose === "enroll" ? "match" : "",
      });
    }
    if (path.endsWith("/finish"))
      return Response.json({
        token: "test-" + logins,
        deviceId: "browser",
        expiresIn: 60,
      });
    expect(init.credentials).toBe("omit");
    const bearer = new Headers(init.headers).get("Authorization");
    if (path.endsWith("/settings")) {
      writes++;
      return new Response(null, { status: 401 });
    }
    if (path.endsWith("/revoke")) {
      revoked = true;
      return Response.json({ revoked });
    }
    return bearer === "Bearer test-1"
      ? new Response(null, { status: 401 })
      : Response.json({ ok: true });
  });
  const lock = vi.fn();
  const client = new Access(lock);
  await client.enroll(() => {});
  expect(
    await Promise.all([client.read("overview"), client.read("daily")]),
  ).toEqual([{ ok: true }, { ok: true }]);
  expect(logins).toBe(2);
  await expect(client.save({})).rejects.toMatchObject({ status: 401 });
  expect(writes).toBe(1);
  expect(logins).toBe(2);
  expect(client.device).toBeUndefined();
  expect(lock).toHaveBeenCalledExactlyOnceWith("interrupted");
  expect(await client.login()).toBe(true);
  expect(writes).toBe(1);
  await client.revoke("browser");
  expect(revoked).toBe(true);
  expect(lock).toHaveBeenLastCalledWith("denied");
  expect(await client.login()).toBe(false);
});
test.each([
  ["browser", 401, "denied"],
  ["browser", 503, "denied"],
  ["other", 401, "interrupted"],
  ["other", 403, "denied"],
] as const)("revoke %s (%i): lock once, forget only on self-revoke", async (id, status, reason) => {
  let attempts = 0;
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    if (path.endsWith("/challenge"))
      return Response.json({ id: "i", challenge: "AAEC", phrase: "match" });
    if (path.endsWith("/finish"))
      return Response.json({
        token: "test",
        deviceId: "browser",
        expiresIn: 60,
      });
    expect(path).toBe("/api/v2/access/revoke");
    expect(JSON.parse(String(init.body))).toEqual({ id });
    attempts++;
    return new Response(null, { status });
  });
  const locked = vi.fn();
  const access = new Access(locked);
  await access.enroll(() => {});
  await expect(access.revoke(id)).rejects.toMatchObject({ status });
  expect(locked).toHaveBeenCalledExactlyOnceWith(reason);
  expect(access.device).toBeUndefined();
  expect(await access.login()).toBe(id !== "browser");
  expect(attempts).toBe(1);
});
