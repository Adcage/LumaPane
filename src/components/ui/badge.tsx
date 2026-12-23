import * as React from 'react';
import { cva, type VariantProps } from 'class-variance-authority';

import { cn } from '@/lib/utils';

export const badgeVariants = cva(
  [
    'inline-flex items-center gap-1 rounded-[var(--radius-pill)] border px-2 py-0.5',
    'text-xs font-medium leading-tight transition-colors duration-[var(--motion-fast)]',
  ].join(' '),
  {
    variants: {
      variant: {
        default:
          'border-transparent bg-[var(--accent-subtle)] text-[var(--accent-primary)]',
        secondary:
          'border-[var(--border-subtle)] bg-[var(--surface-control)] text-[var(--text-secondary)]',
        outline:
          'border-[var(--border-strong)] bg-transparent text-[var(--text-primary)]',
        success:
          'border-transparent bg-[var(--status-success-subtle)] text-[var(--status-success)]',
        warning:
          'border-transparent bg-[var(--status-warning-subtle)] text-[var(--status-warning)]',
        danger:
          'border-transparent bg-[var(--status-danger-subtle)] text-[var(--status-danger)]',
      },
    },
    defaultVariants: {
      variant: 'default',
    },
  },
);

export interface BadgeProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

export const Badge = React.forwardRef<HTMLSpanElement, BadgeProps>(
  ({ className, variant, ...props }, ref) => (
    <span ref={ref} className={cn(badgeVariants({ variant }), className)} {...props} />
  ),
);
Badge.displayName = 'Badge';
