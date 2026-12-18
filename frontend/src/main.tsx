import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { Activity, Moon, Sun, ShieldCheck } from "lucide-react";
import { MotionConfig } from "motion/react";
import { Access, HttpError } from "./access";
import { Button, Box, Language, useText, Problem, Busy } from "./ui";
import { Dashboard } from "./dashboard";
import "./style.css";

// Только подписи. В обоих клиентах остаётся один и тот же протокол привязки.
const desktop = navigator.userAgent.includes("HermesAnalyticsDesktop/1");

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
    "checking" | "new" | "denied" | "error" | "open"
  >("checking");
  const [phrase, show] = useState("");
  const [api] = useState(() => new Access(() => set("denied")));
  async function connect(enroll = false) {
    set("checking");
    show("");
    try {
      set((await (enroll ? api.enroll(show) : api.login())) ? "open" : "new");
    } catch (e) {
      set(
        e instanceof HttpError && [401, 403].includes(e.status)
          ? "denied"
          : "error",
      );
    } finally {
      show("");
    }
  }
  useEffect(() => {
    void connect();
  }, []);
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
            <Box title={t("Доступ с этого Mac", "Access from this Mac")}>
              <div className="stack">
                {phrase ? (
                  <div role="status">
                    {t(
                      "Сверьте фразу в системном окне",
                      "Compare this phrase with the system prompt",
                    )}
                    <strong className="block text-xl">{phrase}</strong>
                  </div>
                ) : state === "checking" ? (
                  <Busy />
                ) : (
                  <>
                    {state === "error" && <Problem retry={() => connect()} />}
                    {state === "denied" && (
                      <p role="alert">
                        {t(
                          "Доступ закрыт. Чтобы подключиться снова, подтвердите привязку.",
                          "Access is closed. Confirm enrollment to reconnect.",
                        )}
                      </p>
                    )}
                    <p>
                      {desktop
                        ? t(
                            "Сверьте код и подтвердите доступ в системном окне. При следующем запуске приложение войдёт автоматически.",
                            "Compare the code and confirm access in the system prompt. The app will sign in automatically next time.",
                          )
                        : t(
                            "Подтвердите доверие в системном окне. При следующем открытии браузер войдёт автоматически.",
                            "Confirm access in the system prompt. This browser will sign in automatically next time.",
                          )}
                    </p>
                    <Button onClick={() => connect(true)}>
                      <ShieldCheck data-icon="inline-start" />
                      {desktop
                        ? t("Доверять приложению", "Trust this app")
                        : t("Доверять этому браузеру", "Trust this browser")}
                    </Button>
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
