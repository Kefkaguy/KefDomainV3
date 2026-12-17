import type { NextConfig } from "next";

const config: NextConfig = {
  compress: false,
  devIndicators: false,
  async rewrites() {
    return [{
      source: "/engine/:path*",
      destination: `http://127.0.0.1:${process.env.KEF_API_PORT ?? "4710"}/:path*`,
    }];
  },
};
export default config;
