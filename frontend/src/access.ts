const base = "/api/v2/access/";
const algorithm = { name: "ECDSA", namedCurve: "P-256" };
const encode = (value: ArrayBuffer) =>
  btoa(String.fromCharCode(...new Uint8Array(value)))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");

// Read and insert in one transaction so simultaneous tabs cannot replace the winning key.
function stored(
  candidate?: CryptoKeyPair | null,
): Promise<CryptoKeyPair | undefined> {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("hermes-analytics", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("identity");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const db = open.result,
        tx = db.transaction("identity", "readwrite"),
        store = tx.objectStore("identity");
      db.close();
      const get = store.get("browser");
      get.onsuccess = () => {
        try {
          if (candidate === null) store.delete("browser");
          else if (candidate && !get.result) store.add(candidate, "browser");
        } catch (error) {
          // WebKit can reject cloning a CryptoKey before it starts a write.
          tx.abort();
          reject(error);
        }
      };
      tx.onabort = () => reject(tx.error);
      tx.oncomplete = () => resolve(get.result ?? candidate ?? undefined);
    };
  });
}
export class HttpError extends Error {
  constructor(public status: number) {
    super(String(status));
  }
}
async function request<T>(
  path: string,
  body?: object,
  token?: string,
): Promise<T> {
  const response = await fetch(path, {
    method: body ? "POST" : "GET",
    cache: "no-store",
    credentials: "omit",
    mode: "same-origin",
    redirect: "error",
    // WebKit suppresses the POST Origin with no-referrer. Only send the local root.
    referrer: body ? "/" : "",
    referrerPolicy: body ? "same-origin" : "no-referrer",
    signal: AbortSignal.timeout(path === base + "finish" ? 120000 : 30000),
    headers: {
      ...(body ? { "Content-Type": "application/json" } : {}),
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: body ? JSON.stringify(body) : undefined,
  });
  if (!response.ok) throw new HttpError(response.status);
  return response.json();
}
type Session = { deviceId: string; token: string; expiresIn: number };
type LockReason = "interrupted" | "denied";
type Purpose = "login" | "enroll";
type Challenge = { id: string; challenge: string; phrase: string };
interface MacIdentity {
  postMessage(action: Purpose): Promise<{ publicKey: string; temporary: boolean } | null>;
  postMessage(proof: Challenge & { purpose: Purpose }): Promise<string>;
  postMessage(action: "forget"): Promise<null>;
}

// Обычные браузеры по-прежнему используют WebCrypto. User-Agent не даёт прав.
function nativeIdentity() {
  const host = globalThis as typeof globalThis & {
    webkit?: { messageHandlers?: { hermesIdentity?: MacIdentity } };
  };
  return host.webkit?.messageHandlers?.hermesIdentity;
}

export class Access {
  private session?: Session;
  private readonly mac = nativeIdentity();
  private temporaryMac = false;
  private windowKeys?: CryptoKeyPair;
  private deadline = 0;
  private epoch = 0;
  constructor(private lock: (reason: LockReason) => void) {}
  get desktop() {
    return !!this.mac;
  }
  get device() {
    return this.session?.deviceId;
  }
  get temporary() {
    return this.temporaryMac || !!this.windowKeys;
  }
  async login() {
    return this.authenticate("login");
  }
  async enroll(show: (phrase: string) => void) {
    return this.authenticate("enroll", show);
  }
  private async identity(purpose: Purpose) {
    const mac = this.mac;
    if (mac) {
      const key = await mac.postMessage(purpose);
      if (!key) return;
      this.temporaryMac = key.temporary;
      return {
        publicKey: key.publicKey,
        sign: (proof: Challenge) => mac.postMessage({ purpose, ...proof }),
      };
    }
    let keys = this.windowKeys ?? (await stored());
    if (!keys && purpose === "enroll") {
      const candidate = await crypto.subtle.generateKey(algorithm, false, [
        "sign", "verify",
      ]);
      try {
        keys = await stored(candidate);
      } catch (error) {
        if (!(error instanceof DOMException) || error.name !== "DataCloneError")
          throw error;
        // Keep the non-exportable key in this window. The same signature and owner
        // confirmation are still required; never serialize private key material.
        this.windowKeys = candidate;
        keys = candidate;
      }
    }
    if (!keys) return;
    const { publicKey, privateKey } = keys;
    return {
      publicKey: encode(await crypto.subtle.exportKey("raw", publicKey)),
      async sign({ challenge }: Challenge) {
        const bytes = Uint8Array.from(
          atob(challenge.replaceAll("-", "+").replaceAll("_", "/")),
          (c) => c.charCodeAt(0),
        );
        return encode(await crypto.subtle.sign(
          { name: "ECDSA", hash: "SHA-256" }, privateKey, bytes,
        ));
      },
    };
  }
  private async authenticate(purpose: Purpose, show?: (s: string) => void) {
    const start = this.epoch;
    const key = await this.identity(purpose);
    if (!key) return false;
    const { id, challenge, phrase } = await request<Challenge>(
      base + "challenge", { publicKey: key.publicKey, purpose },
    );
    if (!id || !/^[-_a-zA-Z0-9]+$/.test(challenge) || (show && !phrase))
      throw new Error("challenge");
    show?.(phrase);
    const signature = await key.sign({ id, challenge, phrase });
    if (start !== this.epoch) throw new Error("locked");
    const session = await request<Session>(base + "finish", { id, signature });
    if (
      !session.token ||
      !session.deviceId ||
      !(session.expiresIn > 0) ||
      start !== this.epoch
    )
      throw new Error("session");
    this.session = session;
    this.deadline = Date.now() + session.expiresIn * 1000;
    return true;
  }

  private pending?: Promise<void>;
  private renew() {
    return (this.pending ??= this.login()
      .then((ok) => {
        if (!ok) throw new HttpError(401);
      })
      .finally(() => {
        this.pending = undefined;
      }));
  }
  private clear(reason: LockReason) {
    this.epoch++;
    this.session = undefined;
    this.lock(reason);
  }
  private async protectedRequest<T>(
    path: string,
    body?: object,
    selfRevoke = false,
  ): Promise<T> {
    const epoch = this.epoch;
    try {
      if (!this.session) throw new HttpError(401);
      if (Date.now() >= this.deadline) await this.renew();
      const session = this.session;
      if (!session || epoch !== this.epoch) throw new Error("locked");
      let result: T;
      try {
        result = await request<T>(path, body, session.token);
      } catch (error) {
        // Only safe reads survive a service restart. A POST may already have taken effect.
        if (
          body ||
          !(error instanceof HttpError) ||
          error.status !== 401 ||
          epoch !== this.epoch
        )
          throw error;
        if (session === this.session) await this.renew();
        if (epoch !== this.epoch || !this.session) throw new Error("locked");
        result = await request<T>(path, undefined, this.session.token);
      }
      if (epoch !== this.epoch) throw new Error("locked");
      return result;
    } catch (error) {
      // Self-revocation always locks in revoke(), even if the response is lost.
      if (
        !selfRevoke &&
        epoch === this.epoch &&
        error instanceof HttpError &&
        [401, 403].includes(error.status)
      )
        this.clear(body && error.status === 401 ? "interrupted" : "denied");
      throw error;
    }
  }
  read<T>(path: string) {
    return this.protectedRequest<T>("/api/v1/" + path);
  }
  save(body: object) {
    return this.protectedRequest<{ saved: boolean }>("/api/v1/settings", body);
  }
  devices() {
    return this.protectedRequest<{
      items: { id: string; created: number; last: number }[];
    }>(base + "devices");
  }
  async revoke(id: string) {
    const self = id === this.device;
    try {
      const result = await this.protectedRequest<{ revoked: boolean }>(
        base + "revoke",
        { id },
        self,
      );
      if (result.revoked !== true) throw new Error("revoke");
    } finally {
      // Ответ мог пропасть после записи: при самоотзыве локальный доступ закрывается в любом случае.
      if (self) {
        this.clear("denied");
        if (this.mac) {
          this.temporaryMac = false;
          await this.mac.postMessage("forget");
        } else if (this.windowKeys) this.windowKeys = undefined;
        else await stored(null);
      }
    }
  }
}
