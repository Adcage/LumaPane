import * as React from 'react';

import { cn } from '@/lib/utils';

export interface SettingCardProps {
  title: string;
  description?: string;
  icon?: React.ReactNode;
  badge?: React.ReactNode;
  control?: React.ReactNode;
  children?: React.ReactNode;
  disabled?: boolean;
  className?: string;
  testId?: string;
}

export function SettingCard({
  title,
  description,
  icon,
  badge,
  control,
  children,
  disabled = false,
  className,
  testId,
}: SettingCardProps) {
  return (
    <div
      data-testid={testId}
      aria-disabled={disabled || undefined}
      className={cn(
        'rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] shadow-[var(--shadow-card)]',
        'transition-colors duration-[var(--motion-fast)] hover:bg-[var(--surface-card-hover)]',
        disabled && 'opacity-60',
        className,
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5 sm:flex-nowrap">
        <div className="flex min-w-0 flex-1 items-start gap-3">
          {icon && (
            <span
              className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--radius-control)] bg-[var(--surface-control)] text-[var(--text-secondary)]"
              aria-hidden="true"
            >
              {icon}
            </span>
          )}
          <div className="min-w-0 flex-1 space-y-0.5">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-sm font-medium leading-snug text-[var(--text-primary)]">
                {title}
              </span>
              {badge}
            </div>
            {description && (
              <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
                {description}
              </p>
            )}
          </div>
        </div>
        {control && <div className="flex shrink-0 items-center gap-2">{control}</div>}
      </div>
      {children && (
        <div className="border-t border-[var(--border-subtle)] px-4 py-3">{children}</div>
      )}
    </div>
  );
}
