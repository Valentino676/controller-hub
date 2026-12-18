import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import {
  Activity, Battery, ChevronRight, Download, Gamepad2, Home, Layers3,
  RefreshCw, Settings, ShieldCheck, SlidersHorizontal, Usb, Zap, Minus, Square, X
} from "lucide-react";