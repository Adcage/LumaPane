import * as React from 'react';

import { cn } from '@/lib/utils';

export interface InputProps extends React.InputHTMLAttributes<HTMLInputElement> {
  invalid?: boolean;
}

export const Input = React.forwardRef<HTMLInputElement, InputProps>(
  ({ className, type = 'text', invalid = false, ...props }, ref) => (
    <input
      ref={ref}
      type={type}
      aria-invalid={invalid || props['aria-invalid'] ? true : undefined}
      className={cn(
        'flex h-9 w-full rounded-[var(--radius-control)] border px-3 py-1.5 text-sm',
        'bg-[var(--surface-control)] text-[var(--text-primary)] placeholder:text-[var(--text-muted)]',
        'transition-colors duration-[var(--motion-fast)]',
        'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-offset-1 focus-visible:ring-offset-[var(--surface-canvas)]',
        'disabled:cursor-not-allowed disabled:opacity-50',
        invalid
          ? 'border-[var(--status-danger)] focus-visible:ring-[var(--status-danger)]'
          : 'border-[var(--border-strong)] hover:border-[var(--text-muted)] focus-visible:border-[var(--accent-primary)] focus-visible:ring-[var(--accent-primary)]',
        className,
      )}
      {...props}
    />
  ),
);
Input.displayName = 'Input';
