import { Keyboard } from "react-native";
import type { Schemas } from "@piqueld/client";

import { useChange } from "./change.ts";
import { configure, type Configuration, type Target } from "./commands.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { toast } from "./toast.tsx";

/** The saved configuration a form edits, in its application. */
export interface Configured {
  profile: ViewProfile;
  application: Target["application"];
  spec: Partial<Schemas["ApplicationSpec"]>;
}

interface Review {
  title: string;
  message?: string;
  verb?: string;
  destructive?: boolean;
  edit: Configuration;
  done?: () => void;
}

/** Saves one part of the configuration once confirmed. Saving never deploys. */
export function useSave({ profile, application }: Omit<Configured, "spec">) {
  const { pending, confirm } = useChange(profile);
  return {
    pending,
    save: ({ title, message, verb = "Save", destructive = false, edit, done }: Review) => {
      Keyboard.dismiss();
      confirm(
        title,
        [
          message,
          "Nothing deploys now. If the manifest comes from Git, its next update replaces this.",
        ]
          .filter(Boolean)
          .join("\n\n"),
        verb,
        destructive,
        (client, current, key, signal) =>
          configure(client, current, application, edit, key, signal),
        (generation) => {
          done?.();
          toast(`Saved revision ${String(generation)}. Deploy to apply it.`);
        },
      );
    },
  };
}
