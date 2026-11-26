import Image from "next/image";

export function BrandMark() {
  return (
    <Image
      src="/resonance-logo.svg"
      alt=""
      width={24}
      height={24}
      className="size-6 brightness-0 invert"
    />
  );
}
