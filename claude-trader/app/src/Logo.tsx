// App logo: the glowing crab with green candles (the same image as the app and extension icons).
import logoUrl from "./assets/logo.png";

export default function Logo({ size = 24, title }: { size?: number; title?: string }) {
  return (
    <img
      src={logoUrl}
      width={size}
      height={size}
      alt={title ?? ""}
      aria-hidden={title ? undefined : true}
      draggable={false}
      style={{ display: "block", borderRadius: Math.round(size * 0.22), objectFit: "cover" }}
    />
  );
}
