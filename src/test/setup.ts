import "@testing-library/jest-dom/vitest";

// jsdom'da ImageData yok; decodePage yalnızca data/width/height kullanır.
if (typeof globalThis.ImageData === "undefined") {
  globalThis.ImageData = class {
    constructor(
      public data: Uint8ClampedArray,
      public width: number,
      public height: number,
    ) {}
  } as unknown as typeof ImageData;
}

// jsdom'da matchMedia yok; "system" teması açık tema olarak çözülür.
if (typeof window !== "undefined" && !window.matchMedia) {
  window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
}

// Testler Türkçe arayüzle yazılır: kayıtlı dil yokken Windows dili Türkçe sayılır.
if (typeof navigator !== "undefined") Object.defineProperty(navigator, "language", { value: "tr-TR", configurable: true });
