import type { Metadata } from "next";
import "./globals.css";

export const metadata: Metadata = {
  title: "KefDomain / Spatial Workbench",
  description: "Live Adaptive XYZ construction and Blender telemetry.",
};

export default function Layout({ children }: Readonly<{ children: React.ReactNode }>) {
  return <html lang="en"><body>{children}</body></html>;
}
