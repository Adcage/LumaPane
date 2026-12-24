import { ShieldAlert, ShieldCheck } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { useI18n } from '@/lib/i18n';
import { cn } from '@/lib/utils';

export interface AdminStatusBadgeProps {
  isElevated: boolean;
  onRequestAdminRestart?: () => void;
  restarting?: boolean;
  showAction?: boolean;
  compact?: boolean;
  className?: string;
  testId?: string;
}

export function AdminStatusBadge({
  isElevated,
  onRequestAdminRestart,
  restarting = false,
  showAction = true,
  compact = false,
  className,
  testId = 'admin-status-badge',
}: AdminStatusBadgeProps) {
  const { t } = useI18n();

  if (compact) {
    const fullText = isElevated ? t('admin.elevatedBadge') : t('admin.standardBadge');
    const shortText = isElevated ? t('admin.elevatedShort') : t('admin.standardShort');
    return (
      <div data-testid={testId} className={cn('inline-flex max-w-full items-center', className)}>
        <Tooltip>
          <TooltipTrigger asChild>
            <Badge
              variant={isElevated ? 'success' : 'warning'}
              className="max-w-full cursor-help gap-1.5 px-2.5 py-1 text-[11px]"
              title={fullText}
            >
              {isElevated ? (
                <ShieldCheck className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              ) : (
                <ShieldAlert className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              )}
              <span className="truncate">{shortText}</span>
            </Badge>
          </TooltipTrigger>
          <TooltipContent side="top" align="start" className="max-w-[260px] text-xs">
            {fullText}
          </TooltipContent>
        </Tooltip>
      </div>
    );
  }

  if (isElevated) {
    return (
      <div data-testid={testId} className={cn('inline-flex flex-wrap items-center gap-2', className)}>
        <Badge variant="success" className="gap-1.5 px-2.5 py-1">
          <ShieldCheck className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span>{t('admin.elevatedBadge')}</span>
        </Badge>
      </div>
    );
  }

  return (
    <div data-testid={testId} className={cn('inline-flex flex-wrap items-center gap-2', className)}>
      <Badge variant="warning" className="gap-1.5 px-2.5 py-1">
        <ShieldAlert className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
        <span>{t('admin.standardBadge')}</span>
      </Badge>
      {showAction && onRequestAdminRestart && (
        <Button
          size="sm"
          variant="outline"
          disabled={restarting}
          data-testid={`${testId}-restart`}
          onClick={onRequestAdminRestart}
        >
          {restarting ? t('admin.requesting') : t('admin.restartAsAdmin')}
        </Button>
      )}
    </div>
  );
}
