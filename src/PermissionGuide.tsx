import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { CheckCircle2, ChevronLeft, ShieldCheck } from "lucide-react";

interface PermissionGuideContext {
  accessibility: boolean;
  screenRecording: boolean;
  inputMonitoring: boolean;
  systemSettingsOpen: boolean;
  authPromptVisible: boolean;
}

const STEPS = [
  {
    id: 1,
    text: "Click + below the app list (or open Privacy & Security)",
  },
  {
    id: 2,
    text: "Choose InputInSync under Recently Requested or Accessibility",
  },
  {
    id: 3,
    text: "Enable InputInSync or click Override System Protections",
  },
  {
    id: 4,
    text: "Read and click OK for each prompt, then click Allow Override",
  },
  {
    id: 5,
    text: "Use Touch ID, or click Use Password..., enter your password and click Modify Settings",
  },
];

export default function PermissionGuide() {
  const [ctx, setCtx] = useState<PermissionGuideContext>({
    accessibility: false,
    screenRecording: false,
    inputMonitoring: false,
    systemSettingsOpen: true,
    authPromptVisible: false,
  });
  const [activeStep, setActiveStep] = useState<number>(1);

  useEffect(() => {
    const poll = () => {
      invoke<PermissionGuideContext>("get_permission_guide_context")
        .then((res) => {
          setCtx(res);
          if (res.authPromptVisible) {
            setActiveStep(5);
          } else if (res.systemSettingsOpen && activeStep === 1) {
            setActiveStep(2);
          }
        })
        .catch(() => {});
    };
    poll();
    const timer = setInterval(poll, 550);
    return () => clearInterval(timer);
  }, [activeStep]);

  const allGranted = ctx.accessibility && ctx.screenRecording;

  const handleClose = () => {
    invoke("close_permission_guide").catch(() => {});
  };

  const handleReopenSettings = () => {
    invoke("open_permission_guide", { kind: "all" }).catch(() => {});
  };

  return (
    <main className="min-h-screen w-full bg-[#1C1B1A] text-[#E6E1DF] p-4 flex flex-col justify-between gap-3 select-none">
      {/* Header */}
      <header className="flex items-center justify-between gap-2 pb-2 border-b border-[#3B3734]">
        <div className="flex items-center gap-2 min-w-0">
          <button
            type="button"
            onClick={() => setActiveStep((s) => Math.max(1, s - 1))}
            className="p-1 rounded hover:bg-[#2B2A28] text-[#D8C3AD]"
            aria-label="Previous step"
          >
            <ChevronLeft className="w-4 h-4" />
          </button>
          <h1 className="text-[13px] font-semibold tracking-tight truncate">
            Device Control and Data Access
          </h1>
        </div>
      </header>

      {/* Live TCC Permission Badges */}
      <div className="flex items-center gap-1.5 text-[11px] font-mono">
        <span
          className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full border ${
            ctx.accessibility
              ? "bg-[#064E3B] text-[#A7F3D0] border-[#34D399]/30"
              : "bg-[#2B2A28] text-[#D8C3AD] border-[#3B3734]"
          }`}
        >
          <span
            className={`w-1.5 h-1.5 rounded-full ${
              ctx.accessibility ? "bg-[#34D399]" : "bg-[#FBBF24]"
            }`}
          />
          Accessibility
        </span>
        <span
          className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full border ${
            ctx.screenRecording
              ? "bg-[#064E3B] text-[#A7F3D0] border-[#34D399]/30"
              : "bg-[#2B2A28] text-[#D8C3AD] border-[#3B3734]"
          }`}
        >
          <span
            className={`w-1.5 h-1.5 rounded-full ${
              ctx.screenRecording ? "bg-[#34D399]" : "bg-[#FBBF24]"
            }`}
          />
          Screen
        </span>
      </div>

      {/* Numbered Steps */}
      <ol className="flex-1 flex flex-col gap-1.5 justify-center">
        {STEPS.map((step) => {
          const isActive = !allGranted && activeStep === step.id;
          return (
            <li key={step.id}>
              <button
                type="button"
                onClick={() => setActiveStep(step.id)}
                className={`w-full text-left px-2.5 py-2 rounded-lg border flex items-start gap-2.5 transition-colors ${
                  isActive
                    ? "bg-[#1D3557] border-[#3B82F6]/60 text-white"
                    : "bg-transparent border-transparent hover:bg-[#2B2A28]/70 text-[#D8C3AD]"
                }`}
              >
                <span
                  className={`w-5 h-5 rounded-full text-[11px] font-semibold flex items-center justify-center shrink-0 mt-0.5 ${
                    isActive
                      ? "bg-[#2563EB] text-white"
                      : "bg-[#2B2A28] text-[#A08E7A]"
                  }`}
                >
                  {step.id}
                </span>
                <span className="text-[12px] leading-[17px]">{step.text}</span>
              </button>
            </li>
          );
        })}
      </ol>

      {/* Completion or Footer Navigation */}
      {allGranted ? (
        <div className="rounded-lg bg-[#064E3B] border border-[#34D399]/40 p-2.5 flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-[#A7F3D0] text-xs font-medium">
            <CheckCircle2 className="w-4 h-4 text-[#34D399] shrink-0" />
            <span>All permissions granted!</span>
          </div>
          <button
            type="button"
            onClick={handleClose}
            className="px-2.5 py-1 rounded bg-[#34D399] text-[#022C22] text-xs font-semibold"
          >
            Done
          </button>
        </div>
      ) : (
        <footer className="flex items-center justify-between pt-2 border-t border-[#3B3734]">
          <button
            type="button"
            onClick={() => setActiveStep((s) => Math.max(1, s - 1))}
            className="p-1.5 rounded bg-[#2B2A28] border border-[#3B3734] text-[#D8C3AD] hover:text-white"
            aria-label="Back"
          >
            <ChevronLeft className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={handleReopenSettings}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded bg-[#2B2A28] border border-[#3B3734] text-xs text-[#E6E1DF] hover:border-[#F59E0B]"
          >
            <ShieldCheck className="w-3.5 h-3.5 text-[#F59E0B]" />
            <span>Open Privacy Settings</span>
          </button>
        </footer>
      )}
    </main>
  );
}
