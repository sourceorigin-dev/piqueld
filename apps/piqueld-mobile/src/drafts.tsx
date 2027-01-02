import { usePreventRemove } from "expo-router";
import {
  createContext,
  use,
  useCallback,
  useId,
  useLayoutEffect,
  useState,
  type ReactNode,
} from "react";
import { Alert } from "react-native";

import { Row, Section } from "./ui.tsx";

function discard(message: string, leave: () => void) {
  Alert.alert("Discard unsaved changes?", message, [
    { text: "Keep editing", style: "cancel" },
    { text: "Discard", style: "destructive", onPress: leave },
  ]);
}

/** Screens with edits in the open profile, including those on other tabs. */
const EditedScreens = createContext<Set<() => void> | null>(null);

export function ProfileDrafts({ children }: { children: ReactNode }) {
  const [screens] = useState(() => new Set<() => void>());
  return <EditedScreens value={screens}>{children}</EditedScreens>;
}

export function useLeaveProfile() {
  const screens = use(EditedScreens);
  return useCallback(
    (leave: () => void) => {
      if (screens === null || screens.size === 0) leave();
      else
        discard("Leaving this profile discards edits on all its tabs.", () => {
          for (const clear of screens) clear();
          leave();
        });
    },
    [screens],
  );
}

interface Editing {
  dirty: boolean;
  mark: (id: string, dirty: boolean) => void;
  saved: (id: string) => void;
  report: (message: string | undefined) => void;
}

const Current = createContext<Editing | null>(null);

/** One navigation guard for all the independently saved sections of a screen. */
export function DraftScreen({ children }: { children: ReactNode }) {
  const screens = use(EditedScreens);
  const [sections] = useState(() => new Set<string>());
  const [dirty, setDirty] = useState(false);
  const [problem, report] = useState<string>();
  const [reset, setReset] = useState(0);
  const mark = useCallback(
    (id: string, changed: boolean) => {
      if (changed) sections.add(id);
      else sections.delete(id);
      setDirty(sections.size > 0);
      if (sections.size === 0) report(undefined);
    },
    [sections],
  );
  const release = usePreventRemove(dirty, ({ repeat }) => {
    discard("Your changes on this screen haven’t been saved.", () => {
      clear();
      repeat();
    });
  });
  const clear = useCallback(() => {
    sections.clear();
    setReset((version) => version + 1);
    setDirty(false);
    report(undefined);
  }, [sections]);
  useLayoutEffect(() => {
    if (!dirty || screens === null) return;
    function leave() {
      clear();
      release();
    }
    screens.add(leave);
    return () => {
      screens.delete(leave);
    };
  }, [dirty, screens, release, clear]);
  function saved(id: string) {
    mark(id, false);
    report(undefined);
    if (dirty && sections.size === 0) release();
  }
  return (
    <Current key={reset} value={{ dirty, mark, saved, report }}>
      {dirty && problem !== undefined && (
        <Section>
          <Row title="Couldn’t save" detail={problem} icon="exclamationmark.triangle" />
        </Section>
      )}
      {children}
    </Current>
  );
}

/** Track changes without copying field values into navigation or profile storage. */
export function useDraft(changed: boolean) {
  const id = useId();
  const editing = use(Current);
  const mark = editing?.mark;
  useLayoutEffect(() => {
    if (!changed || mark === undefined) return;
    mark(id, true);
    return () => {
      mark(id, false);
    };
  }, [changed, id, mark]);
  return {
    saved: () => editing?.saved(id),
    report: editing?.report,
  };
}

export function useEditing() {
  return use(Current)?.dirty === true;
}

/** Keep the version the user started editing until the last section is saved or discarded. */
export function useOriginal<T>(current: T): T {
  const dirty = useEditing();
  const [original, keep] = useState<{ value: T }>();
  if (dirty && original === undefined && current !== undefined) keep({ value: current });
  if (!dirty && original !== undefined) keep(undefined);
  return dirty && original !== undefined ? original.value : current;
}
