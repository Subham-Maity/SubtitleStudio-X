import { create } from "zustand";
import type { AppRoute, JobUpdateEvent, SettingsTab } from "@/types/studio";

interface AppStoreState {
  route: AppRoute;
  selectedLanguage: string;
  modelsModalOpen: boolean;
  settingsTab: SettingsTab;
  activeJobId: string | null;
  activeJobProgress: JobUpdateEvent | null;
  setRoute: (route: AppRoute) => void;
  setSelectedLanguage: (lang: string) => void;
  setModelsModalOpen: (open: boolean) => void;
  openSettings: (tab: SettingsTab) => void;
  setSettingsTab: (tab: SettingsTab) => void;
  setActiveJobId: (jobId: string | null) => void;
  setActiveJobProgress: (ev: JobUpdateEvent | null) => void;
}

export const useAppStore = create<AppStoreState>((set) => ({
  route: { view: "home" },
  selectedLanguage: "hi",
  modelsModalOpen: false,
  settingsTab: "batch",
  activeJobId: null,
  activeJobProgress: null,
  setRoute: (route) => set({ route }),
  setSelectedLanguage: (selectedLanguage) => set({ selectedLanguage }),
  setModelsModalOpen: (modelsModalOpen) => set({ modelsModalOpen }),
  openSettings: (settingsTab) => set({ settingsTab, modelsModalOpen: true }),
  setSettingsTab: (settingsTab) => set({ settingsTab }),
  setActiveJobId: (activeJobId) => set({ activeJobId }),
  setActiveJobProgress: (activeJobProgress) => set({ activeJobProgress }),
}));
