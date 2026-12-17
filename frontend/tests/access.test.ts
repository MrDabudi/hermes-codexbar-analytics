import { IDBFactory } from "fake-indexeddb";
import { beforeEach, expect, test, vi } from "vitest";
import { Access } from "../src/access";

beforeEach(() => {
  vi.stubGlobal("indexedDB", new IDBFactory());
});
test("synthetic device: explicit enrollment proves possession over decoded bytes, then silent login reuses the same key", async () => {
  const nonce = crypto.getRandomValues(new Uint8Array(32));
  const purposes: string[] = [];
  let pub = "";
  let phrase = "";
  const fetcher = vi.fn(async (path: string, init: RequestInit) => {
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
  await client.login();
  await client.revoke("browser");
  expect(revoked).toBe(true);
  expect(lock).toHaveBeenCalled();
  expect(await client.login()).toBe(false);
});
test("lost response to self-revoke always clears private state and local key", async () => {
  vi.stubGlobal("fetch", async (path: string) => {
    if (path.endsWith("/challenge"))
      return Response.json({ id: "i", challenge: "AAEC", phrase: "match" });
    if (path.endsWith("/finish"))
      return Response.json({
        token: "test",
        deviceId: "browser",
        expiresIn: 60,
      });
    return new Response(null, { status: 503 });
  });
  const locked = vi.fn();
  const access = new Access(locked);
  await access.enroll(() => {});
  await expect(access.revoke("browser")).rejects.toMatchObject({ status: 503 });
  expect(locked).toHaveBeenCalled();
  expect(await access.login()).toBe(false);
});
