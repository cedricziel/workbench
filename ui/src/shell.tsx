import { createContext, useContext } from "react";
import type { Project } from "./projects";

export type ShellContextValue = {
  projectId: string;
  projects: Project[];
  selectProject: (project: Project) => void;
};

export const ShellContext = createContext<ShellContextValue | null>(null);

export function useShell(): ShellContextValue {
  const value = useContext(ShellContext);
  if (!value) {
    throw new Error("useShell must be used inside a ShellContext.Provider");
  }
  return value;
}
