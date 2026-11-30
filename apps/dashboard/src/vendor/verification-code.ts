// From @hintstitch/browser, Apache-2.0. See LICENSE.hintstitch-sdk.
// Use text inputs to preserve leading zeroes and the numeric keyboard on mobile.
export function mountVerificationCode(fieldset: HTMLFieldSetElement) {
  const digits = Array.from({ length: 6 }, (_, index) => {
    const input = document.createElement("input");
    input.type = "text";
    input.inputMode = "numeric";
    input.pattern = "[0-9]";
    input.required = true;
    input.autocomplete = index === 0 ? "one-time-code" : "off";
    input.setAttribute("aria-label", `Digit ${index + 1} of 6`);
    fieldset.append(input);
    return input;
  });

  function place(index: number, value: string) {
    const numbers = value.replace(/\D/g, "");
    if (!numbers) return;
    const start = numbers.length === digits.length ? 0 : index;
    const chunk = numbers.slice(0, digits.length - start);
    for (let i = 0; i < chunk.length; i++) digits[start + i].value = chunk[i];
    digits[Math.min(start + chunk.length, digits.length - 1)].focus();
  }

  digits.forEach((input, index) => {
    input.onfocus = input.onclick = () => input.select();
    input.onpaste = (event) => {
      event.preventDefault();
      place(index, event.clipboardData?.getData("text") ?? "");
    };
    input.oninput = (event) => {
      const inserted = (event as InputEvent).data;
      const value = inserted?.match(/^[0-9]$/) ? inserted : input.value;
      input.value = value.replace(/\D/g, "").slice(0, 1);
      place(index, value);
    };
    input.onkeydown = (event) => {
      if (event.key === "Backspace" && !input.value && index > 0) {
        event.preventDefault();
        digits[index - 1].focus();
        digits[index - 1].value = "";
      } else if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
        event.preventDefault();
        digits[index + (event.key === "ArrowLeft" ? -1 : 1)]?.focus();
      }
    };
  });
  digits[0].focus();
  return () => digits.map((digit) => digit.value).join("");
}
