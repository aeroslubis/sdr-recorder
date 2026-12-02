import React, { useState, useEffect, useRef } from 'react';
import { Calendar, ChevronLeft, ChevronRight } from 'lucide-react';
import { readStoredToken } from '../utils/authStorage';

export interface HistoryDatePickerProps {
  selectedDate: string; // YYYY-MM-DD
  onSelectDate: (date: string) => void;
  activeDates?: string[]; // Array of YYYY-MM-DD strings
  className?: string;
}

/** Format a Date object to YYYY-MM-DD string in local time */
export function formatDate(d: Date): string {
  const year = d.getFullYear();
  const month = String(d.getMonth() + 1).padStart(2, '0');
  const day = String(d.getDate()).padStart(2, '0');
  return `${year}-${month}-${day}`;
}

/** Parse YYYY-MM-DD safely into Date */
export function parseDate(dateStr: string): Date {
  const parts = dateStr.split('-');
  if (parts.length === 3) {
    const y = parseInt(parts[0], 10);
    const m = parseInt(parts[1], 10) - 1;
    const d = parseInt(parts[2], 10);
    return new Date(y, m, d);
  }
  return new Date();
}

export const HistoryDatePicker: React.FC<HistoryDatePickerProps> = ({
  selectedDate,
  onSelectDate,
  activeDates: externalActiveDates,
  className = '',
}) => {
  const [isOpen, setIsOpen] = useState(false);
  const popoverRef = useRef<HTMLDivElement>(null);

  const parsedSelected = parseDate(selectedDate);
  const [viewYear, setViewYear] = useState<number>(parsedSelected.getFullYear());
  const [viewMonth, setViewMonth] = useState<number>(parsedSelected.getMonth()); // 0-indexed

  const [internalActiveDates, setInternalActiveDates] = useState<string[]>([]);

  useEffect(() => {
    const d = parseDate(selectedDate);
    setViewYear(d.getFullYear());
    setViewMonth(d.getMonth());
  }, [selectedDate]);

  useEffect(() => {
    if (externalActiveDates && externalActiveDates.length > 0) return;

    let isMounted = true;
    const monthStr = `${viewYear}-${String(viewMonth + 1).padStart(2, '0')}`;
    const token = readStoredToken() || '';
    const headers: Record<string, string> = {};
    if (token) {
      headers['Authorization'] = `Bearer ${token}`;
    }

    fetch(`/api/recordings/active-dates?month=${monthStr}`, { headers })
      .then((res) => (res.ok ? res.json() : []))
      .then((data: string[]) => {
        if (isMounted && Array.isArray(data)) {
          setInternalActiveDates(data);
        }
      })
      .catch(() => {});

    return () => {
      isMounted = false;
    };
  }, [viewYear, viewMonth, externalActiveDates]);

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (popoverRef.current && !popoverRef.current.contains(e.target as Node)) {
        setIsOpen(false);
      }
    };
    if (isOpen) {
      document.addEventListener('mousedown', handleClickOutside);
    }
    return () => {
      document.removeEventListener('mousedown', handleClickOutside);
    };
  }, [isOpen]);

  const activeDatesSet = new Set(externalActiveDates ?? internalActiveDates);

  const handleGoToday = () => {
    onSelectDate(formatDate(new Date()));
  };

  const daysInMonth = new Date(viewYear, viewMonth + 1, 0).getDate();
  const firstDayOfWeek = new Date(viewYear, viewMonth, 1).getDay();

  const prevMonth = () => {
    if (viewMonth === 0) {
      setViewYear((y) => y - 1);
      setViewMonth(11);
    } else {
      setViewMonth((m) => m - 1);
    }
  };

  const nextMonth = () => {
    if (viewMonth === 11) {
      setViewYear((y) => y + 1);
      setViewMonth(0);
    } else {
      setViewMonth((m) => m + 1);
    }
  };

  const monthNames = [
    'January', 'February', 'March', 'April', 'May', 'June',
    'July', 'August', 'September', 'October', 'November', 'December',
  ];

  const todayStr = formatDate(new Date());

  return (
    <div className={`relative flex flex-col gap-2 ${className}`} ref={popoverRef}>
      {/* Date Navigation & Shortcut Bar */}
      <div className="flex items-center justify-between gap-1.5 p-1 bg-nvr-bg border border-nvr-border rounded-inputs text-xs font-mono">
        <button
          type="button"
          onClick={() => setIsOpen(!isOpen)}
          aria-label="Calendar"
          title="Open Calendar Date Picker"
          className={`flex-1 flex items-center justify-center gap-1.5 px-2.5 py-1 rounded-buttons border transition-colors cursor-pointer ${
            isOpen
              ? 'bg-nvr-accent/15 border-nvr-accent text-nvr-accent'
              : 'bg-nvr-surface border-nvr-border hover:border-nvr-accent text-nvr-text'
          }`}
        >
          <Calendar className="w-3.5 h-3.5 text-nvr-accent" />
          <span className="font-semibold">{selectedDate}</span>
          {activeDatesSet.has(selectedDate) && (
            <span
              className="w-2 h-2 rounded-full bg-nvr-ok"
              title="Contains Transmissions"
            />
          )}
        </button>

        <button
          type="button"
          onClick={handleGoToday}
          aria-label="Today"
          title="Jump to Today"
          className={`px-2.5 py-1 rounded-buttons border text-xs font-mono transition-colors cursor-pointer ${
            selectedDate === todayStr
              ? 'bg-nvr-accent/20 border-nvr-accent text-nvr-accent font-semibold'
              : 'bg-nvr-surface border-nvr-border hover:border-nvr-accent text-nvr-muted hover:text-nvr-text'
          }`}
        >
          Today
        </button>
      </div>

      {/* Calendar Popover */}
      {isOpen && (
        <div className="absolute right-0 top-full mt-2 w-72 bg-nvr-surface border border-nvr-border rounded-cards shadow-sm p-3.5 z-50 select-none">
          <div className="flex items-center justify-between mb-3 pb-2 border-b border-nvr-border">
            <button
              type="button"
              onClick={prevMonth}
              aria-label="Previous Month"
              className="p-1.5 rounded-buttons hover:bg-nvr-elevated text-nvr-muted hover:text-nvr-text border border-transparent hover:border-nvr-border transition-colors cursor-pointer"
            >
              <ChevronLeft className="w-4 h-4" />
            </button>
            <span className="text-xs font-medium font-mono text-nvr-text">
              {monthNames[viewMonth]} {viewYear}
            </span>
            <button
              type="button"
              onClick={nextMonth}
              aria-label="Next Month"
              className="p-1.5 rounded-buttons hover:bg-nvr-elevated text-nvr-muted hover:text-nvr-text border border-transparent hover:border-nvr-border transition-colors cursor-pointer"
            >
              <ChevronRight className="w-4 h-4" />
            </button>
          </div>

          <div className="grid grid-cols-7 gap-1 text-center text-[10px] font-mono text-nvr-muted mb-1.5">
            <span>Su</span>
            <span>Mo</span>
            <span>Tu</span>
            <span>We</span>
            <span>Th</span>
            <span>Fr</span>
            <span>Sa</span>
          </div>

          <div className="grid grid-cols-7 gap-1">
            {Array.from({ length: firstDayOfWeek }).map((_, i) => (
              <div key={`blank-${i}`} className="h-8" />
            ))}

            {Array.from({ length: daysInMonth }).map((_, i) => {
              const day = i + 1;
              const dateStr = `${viewYear}-${String(viewMonth + 1).padStart(2, '0')}-${String(
                day
              ).padStart(2, '0')}`;
              const isSelected = dateStr === selectedDate;
              const isToday = dateStr === todayStr;
              const isFuture = dateStr > todayStr;
              const hasRecordings = activeDatesSet.has(dateStr);

              return (
                <button
                  key={dateStr}
                  type="button"
                  disabled={isFuture}
                  onClick={() => {
                    if (isFuture) return;
                    onSelectDate(dateStr);
                    setIsOpen(false);
                  }}
                  className={`h-8 rounded-inputs relative flex flex-col items-center justify-center text-xs font-mono transition-colors ${
                    isFuture
                      ? 'opacity-30 text-nvr-muted cursor-not-allowed pointer-events-none'
                      : isSelected
                      ? 'bg-nvr-accent/20 border border-nvr-accent text-nvr-text font-bold cursor-pointer'
                      : isToday
                      ? 'bg-nvr-elevated border border-nvr-border text-nvr-accent font-semibold hover:border-nvr-accent cursor-pointer'
                      : 'hover:bg-nvr-elevated text-nvr-muted hover:text-nvr-text cursor-pointer'
                  }`}
                >
                  <span>{day}</span>
                  {hasRecordings && !isFuture && (
                    <span
                      aria-label="has-recording"
                      className="absolute bottom-1 w-1.5 h-1.5 rounded-full bg-nvr-ok"
                    />
                  )}
                </button>
              );
            })}
          </div>

          <div className="mt-3 pt-2 border-t border-nvr-border flex items-center justify-between text-[10px] font-mono text-nvr-muted">
            <div className="flex items-center gap-1.5">
              <span className="w-1.5 h-1.5 rounded-full bg-nvr-ok inline-block" />
              <span>Recorded Calls</span>
            </div>
            <button
              type="button"
              onClick={() => {
                onSelectDate(todayStr);
                setIsOpen(false);
              }}
              className="text-nvr-accent hover:underline cursor-pointer"
            >
              Jump to Today
            </button>
          </div>
        </div>
      )}
    </div>
  );
};
