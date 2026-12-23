import * as React from 'react';

import { cn } from '@/lib/utils';

export interface SettingSectionProps {
  title: string;
  subtitle?: string;
  icon?: React.ReactNode;
  action?: React.ReactNode;
  children: React.ReactNode;
  className?: string;
  testId?: string;
}

export function SettingSection({
  title,
  subtitle,
  icon,
  action,
  children,
  className,
  testId,
}: SettingSectionProps) {
  return (
    <section
      data-testid={testId}
      className={cn('space-y-3', className)}
    >
      <div className="flex items-end justify-between gap-4 px-0.5">
        <div className="flex items-start gap-2.5">
          {icon && (
            <span
              className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--radius-control)] bg-[var(--accent-subtle)] text-[var(--accent-primary)]"
              aria-hidden="true"
            >
              {icon}
            </span>
          )}
          <div className="space-y-0.5">
            <h2 className="text-sm font-semibold tracking-tight text-[var(--text-primary)]">
              {title}
            </h2>
            {subtitle && (
              <p className="text-xs leading-relaxed text-[var(--text-muted)]">{subtitle}</p>
            )}
          </div>
        </div>
        {action && <div className="shrink-0">{action}</div>}
      </div>
      <div className="space-y-2">{children}</div>
    </section>
  );
}
