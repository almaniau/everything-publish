import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  test: {
    environment: 'jsdom',
    setupFiles: ['ui/src/test/setup.ts'],
    include: ['ui/src/**/*.test.{ts,tsx}'],
    coverage: {
      provider: 'v8',
      include: ['ui/src/**/*.{ts,tsx}'],
      exclude: ['ui/src/main.tsx', 'ui/src/**/*.test.{ts,tsx}', 'ui/src/test/**'],
      thresholds: { lines: 80, functions: 80, branches: 80, statements: 80 },
    },
  },
});
