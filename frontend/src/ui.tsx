import { createContext, useContext, type ReactNode } from "react";
import {
  Frame,
  FrameHeader,
  FrameTitle,
  FramePanel,
} from "./components/reui/frame";
import { Button } from "./components/ui/button";
import { Skeleton } from "./components/ui/skeleton";
import { Alert, AlertDescription } from "./components/ui/alert";
export { Button };
export const Language = createContext(false);
export function useText() {
  const en = useContext(Language);
  return (ru: string, english: string) => (en ? english : ru);
}
export function Box({
  title,
  action,
  children,
}: {
  title: ReactNode;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <Frame spacing="sm" className="min-w-0">
      <FrameHeader>
        <div className="line">
          <FrameTitle className="mr-auto">{title}</FrameTitle>
          {action}
        </div>
      </FrameHeader>
      <FramePanel className="min-w-0 flex-1">{children}</FramePanel>
    </Frame>
  );
}
export function Problem({ retry }: { retry: () => void }) {
  const t = useText();
  return (
    <Alert variant="destructive">
      <AlertDescription>
        {t(
          "Нет ответа или доступ недоступен. Проверьте локальную службу и хранилище браузера.",
          "Check your local service and browser storage.",
        )}
        <Button variant="outline" onClick={retry}>
          {t("Повторить", "Retry")}
        </Button>
      </AlertDescription>
    </Alert>
  );
}
export function Busy() {
  const t = useText();
  return (
    <div role="status">
      {t("Загрузка…", "Loading…")}
      <Skeleton className="mt-2 h-12" />
    </div>
  );
}
import {
  NativeSelect,
  NativeSelectOption,
} from "./components/ui/native-select";
import { price, fmt, type Query, type Volume } from "./model";
export function Choose({
  label,
  value,
  options,
  change,
}: {
  label: string;
  value: string;
  options: Query;
  change: (v: string) => void;
}) {
  return (
    <NativeSelect
      className="max-w-full"
      aria-label={label}
      value={value}
      onChange={(e) => change(e.target.value)}
    >
      {Object.entries(options).map(([v, s]) => (
        <NativeSelectOption key={v} value={v}>
          {s}
        </NativeSelectOption>
      ))}
    </NativeSelect>
  );
}
export function Amount({ v }: { v: Volume }) {
  const t = useText();
  return (
    <span className="amount">
      <strong>{fmt(v.total, t)}</strong>
      <span>{price(v, t)}</span>
    </span>
  );
}
