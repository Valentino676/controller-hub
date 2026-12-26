/// <reference types="vite/client" />

interface ImportMetaEnv {
  readonly VITE_UPDATER_ENABLED?: string;
  readonly VITE_FIVEM_ENABLED?: string;
  readonly VITE_XINPUT_ENABLED?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
