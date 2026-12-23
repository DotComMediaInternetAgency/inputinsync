import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import PermissionGuide from "./PermissionGuide";
import Settings from "./Settings";
import TabPicker from "./TabPicker";
import Warp from "./Warp";
import "./index.css";

const params = new URLSearchParams(window.location.search);
const view = params.get("view");

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {view === "warp" ? (
      <Warp />
    ) : view === "tab" ? (
      <TabPicker />
    ) : view === "guide" ? (
      <PermissionGuide />
    ) : view === "settings" ? (
      <Settings />
    ) : (
      <App />
    )}
  </React.StrictMode>
);
