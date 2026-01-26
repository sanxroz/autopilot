import { Toaster as Sonner, toast } from "sonner";
import { useTheme } from "../../hooks/useTheme";
import { getThemeMode } from "../../theme";

function Toaster() {
  const theme = useTheme();
  const mode = getThemeMode();

  return (
    <Sonner
      theme={mode}
      position="bottom-right"
      toastOptions={{
        style: {
          background: theme.bg.secondary,
          border: `1px solid ${theme.border.default}`,
          color: theme.text.primary,
          fontSize: "13px",
        },
        classNames: {
          error: "sonner-error",
          success: "sonner-success",
          warning: "sonner-warning",
          info: "sonner-info",
        },
      }}
      style={
        {
          "--normal-bg": theme.bg.secondary,
          "--normal-border": theme.border.default,
          "--normal-text": theme.text.primary,
          "--error-bg": theme.semantic.errorMuted,
          "--error-border": theme.semantic.error,
          "--error-text": theme.semantic.error,
          "--success-bg": theme.semantic.successMuted,
          "--success-border": theme.semantic.success,
          "--success-text": theme.semantic.success,
          "--warning-bg": theme.semantic.warningMuted,
          "--warning-border": theme.semantic.warning,
          "--warning-text": theme.semantic.warning,
          "--info-bg": theme.semantic.infoMuted,
          "--info-border": theme.semantic.info,
          "--info-text": theme.semantic.info,
        } as React.CSSProperties
      }
    />
  );
}

export { Toaster, toast };
