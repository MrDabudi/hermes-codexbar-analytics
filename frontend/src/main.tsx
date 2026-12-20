import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { Activity, Moon, Sun, ShieldCheck } from "lucide-react";
import { MotionConfig } from "motion/react";
import { Access, HttpError } from "./access";
import { Button, Box, Language, useText, Problem, Busy } from "./ui";
import { Dashboard } from "./dashboard";
import "./style.css";

function App() {
  const [en, language] = useState(localStorage.getItem("language") === "en");
  const [dark, theme] = useState(
    (localStorage.getItem("theme") ??
      (matchMedia("(prefers-color-scheme: dark)").matches
        ? "dark"
        : "light")) === "dark",
  );
  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark);
    document.documentElement.lang = en ? "en" : "ru";
  }, [dark, en]);
  return (
    <Language.Provider value={en}>
      <Shell
        changeLanguage={() => {
          localStorage.setItem("language", en ? "ru" : "en");
          language(!en);
        }}
        changeTheme={() => {
          localStorage.setItem("theme", dark ? "light" : "dark");
          theme(!dark);
        }}
        dark={dark}
      />
    </Language.Provider>
  );
}
function Shell({
  changeLanguage,
  changeTheme,
  dark,
}: {
  changeLanguage: () => void;
  changeTheme: () => void;
  dark: boolean;
}) {
  const t = useText();
  const [state, set] = useState<
    "checking" | "new" | "denied" | "interrupted" | "declined" | "blocked" | "busy" | "error" | "open"
  >("checking");
  const [phrase, show] = useState("");
  const [api] = useState(() => new Access(set));
  const desktop = api.desktop;
  async function connect(enroll = false) {
    set("checking");
    show("");
    let receivedCode = false;
    try {
      const ok = enroll
        ? await api.enroll((code) => {
            receivedCode = true;
            show(code);
          })
        : await api.login();
      set(ok ? "open" : "new");
    } catch (e) {
      if (e instanceof HttpError && e.status === 403)
        set(receivedCode ? "declined" : "blocked");
      else if (e instanceof HttpError && e.status === 401)
        set(enroll ? "busy" : "denied");
      else set("error");
    } finally {
      show("");
    }
  }
  useEffect(() => {
    void connect();
  }, []);
  const feedback = {
    denied: t("Подтвердите вход заново на этом Mac.", "Sign in again on this Mac."),
    declined: t(
      "macOS не подтвердила вход. Если запрос не появился, разблокируйте Mac и повторите попытку.",
      "macOS did not confirm sign-in. If no prompt appeared, unlock your Mac and try again.",
    ),
    blocked: t(
      "Служба отклонила запрос до подтверждения. Откройте панель по адресу службы и повторите вход.",
      "The service rejected the request before confirmation. Open the dashboard at the service address and try again.",
    ),
    busy: t(
      "Не удалось завершить вход. Закройте предыдущий запрос macOS и повторите попытку через минуту.",
      "Sign-in could not finish. Close any previous macOS prompt and try again in a minute.",
    ),
  };
  return (
    <>
      <header className="mast">
        <div className="line wrap">
          <Activity aria-hidden className="text-primary" />
          <h1 className="mr-auto">
            Hermes <span>Analytics</span>
          </h1>
          <Button variant="ghost" className="text-foreground" onClick={changeLanguage}>
            {t("EN", "RU")}
          </Button>
          <Button
            variant="outline"
            size="icon"
            aria-label={t("Сменить тему", "Switch theme")}
            onClick={changeTheme}
          >
            {dark ? <Sun /> : <Moon />}
          </Button>
        </div>
      </header>
      {state === "open" ? (
        <Dashboard api={api} />
      ) : (
        <main>
          <div className="gate">
            <Box title={t("Вход в Hermes Analytics", "Sign in to Hermes Analytics")}>
              <div className="stack">
                {phrase ? (
                  <div role="status" className="stack">
                    <strong className="text-center font-mono text-2xl tracking-wider">{phrase}</strong>
                    {t(
                      "Сверьте код с запросом macOS. Если код совпадает, используйте Touch ID или пароль Mac. Если нет — отмените запрос.",
                      "Compare this code with the macOS prompt. If it matches, use Touch ID or your Mac password. Otherwise, cancel.",
                    )}
                    {api.temporary && (
                      <small>
                        {t(
                          "Ключ не удалось сохранить. При следующем открытии понадобится новое подтверждение.",
                          "The key could not be saved. You’ll need to confirm again next time.",
                        )}
                      </small>
                    )}
                  </div>
                ) : state === "checking" ? (
                  <Busy />
                ) : state === "interrupted" ? (
                  <>
                    <p role="alert">
                      {t(
                        "Сеанс прерван. Войдите снова и проверьте, применились ли изменения. Панель не отправит их повторно.",
                        "Your session ended. Sign in again and check whether your changes took effect. The dashboard won’t resubmit them.",
                      )}
                    </p>
                    <Button onClick={() => connect()}>
                      {t("Войти снова", "Sign in again")}
                    </Button>
                  </>
                ) : (
                  <>
                    {state === "error" && (desktop ? (
                      <div role="alert" className="stack">
                        {t(
                          "Не удалось проверить ключ приложения или связаться со службой. Разблокируйте Mac и повторите проверку.",
                          "Could not use the app key or reach the local service. Unlock your Mac and retry.",
                        )}
                        <Button variant="outline" onClick={() => connect()}>
                          {t("Проверить снова", "Check again")}
                        </Button>
                      </div>
                    ) : <Problem retry={() => connect()} />)}
                    {state !== "new" && state !== "error" && (
                      <p role="alert" className="text-[var(--danger)]">{feedback[state]}</p>
                    )}
                    <p>
                      {desktop
                        ? t(
                            "Подтвердите вход один раз. На Mac с Secure Enclave в следующий раз отчёты откроются автоматически.",
                            "Confirm once. On a Mac with Secure Enclave, reports will open automatically next time.",
                          )
                        : t(
                            "Разрешите этому браузеру открывать отчёты и настройки на вашем Mac.",
                            "Allow this browser to open reports and settings on your Mac.",
                          )}
                    </p>
                    <p>
                      {t(
                        "Нажмите кнопку и сравните код на экране с кодом в окне macOS. Если они совпадают, используйте Touch ID или пароль Mac.",
                        "Click below and compare the code here with the one in the macOS prompt. If they match, use Touch ID or your Mac password.",
                      )}
                    </p>
                    <Button onClick={() => connect(true)}>
                      <ShieldCheck data-icon="inline-start" />
                      {desktop
                        ? t("Подтвердить вход в macOS", "Confirm with macOS")
                        : t("Доверять этому браузеру", "Trust this browser")}
                    </Button>
                    <small>
                      {desktop ? t(
                        "Пароль вводите только в системном окне с совпадающим кодом. Доступ к «Связке ключей» для входа не нужен.",
                        "Only enter your password in the system prompt with the matching code. You don’t need to grant Keychain access to sign in.",
                      ) : t(
                        "Пароль вводите только в окне macOS. Hermes Analytics его не получает.",
                        "Only enter your password in the macOS prompt. Hermes Analytics never receives it.",
                      )}
                    </small>
                  </>
                )}
              </div>
            </Box>
          </div>
        </main>
      )}
    </>
  );
}
createRoot(document.getElementById("root")!).render(
  <MotionConfig reducedMotion="user">
    <App />
  </MotionConfig>,
);
