/** An on/off switch. It is a real checkbox, so labels and the keyboard work. */
export default function Toggle({
  checked,
  onChange,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <span className="relative inline-flex shrink-0">
      <input
        type="checkbox"
        role="switch"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
        className="peer appearance-none w-9 h-5 rounded-full cursor-pointer border border-dark-outline-variant bg-dark-surface-container-highest checked:bg-dark-primary-container checked:border-dark-primary-container transition-colors motion-reduce:transition-none"
      />
      <span
        aria-hidden="true"
        className="pointer-events-none absolute top-0.5 left-0.5 w-4 h-4 rounded-full bg-dark-on-surface peer-checked:translate-x-4 transition-transform motion-reduce:transition-none"
      />
    </span>
  );
}
