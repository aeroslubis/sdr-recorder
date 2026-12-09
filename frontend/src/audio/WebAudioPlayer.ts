/**
 * Web Audio Player with DSP Speech Bandpass Filter (300Hz - 3kHz) and Gain Control.
 */

import { ULAW_SAMPLE_RATE, ulawBytesToPcmBytes } from './ulaw';

export class WebAudioPlayer {
  private audioContext: AudioContext | null = null;
  private audio: HTMLAudioElement;
  private sourceNode: MediaElementAudioSourceNode | null = null;
  private filterNode: BiquadFilterNode | null = null;
  private gainNode: GainNode | null = null;
  private analyserNode: AnalyserNode | null = null;

  private dspFilterEnabled: boolean = false;
  private volume: number = 1.0;
  private playbackRate: number = 1.0;
  private currentUrl: string | null = null;

  public onEnded?: () => void;
  public onTimeUpdate?: (currentTimeSec: number, durationSec: number) => void;
  public onStateChange?: (isPlaying: boolean) => void;
  public onError?: (error: any) => void;

  constructor() {
    this.audio = typeof Audio !== 'undefined' ? new Audio() : ({} as HTMLAudioElement);
    if (this.audio.addEventListener) {
      this.audio.addEventListener('ended', this.handleEnded);
      this.audio.addEventListener('timeupdate', this.handleTimeUpdate);
      this.audio.addEventListener('play', this.handlePlay);
      this.audio.addEventListener('pause', this.handlePause);
      this.audio.addEventListener('error', this.handleAudioError);
    }

    this.initAudioContext();
  }

  private initAudioContext(): void {
    try {
      const AudioContextClass =
        window.AudioContext || (window as any).webkitAudioContext;
      if (!AudioContextClass) return;

      this.audioContext = new AudioContextClass();
      this.gainNode = this.audioContext.createGain();
      this.gainNode.gain.setValueAtTime(this.volume, this.audioContext.currentTime);

      if (typeof this.audioContext.createAnalyser === 'function') {
        this.analyserNode = this.audioContext.createAnalyser();
        this.analyserNode.fftSize = 256;
        this.analyserNode.smoothingTimeConstant = 0.8;
      }

      this.filterNode = this.audioContext.createBiquadFilter();
      this.filterNode.type = 'bandpass';
      // Center frequency for speech
      this.filterNode.frequency.setValueAtTime(1650, this.audioContext.currentTime);
      this.filterNode.Q.setValueAtTime(0.7, this.audioContext.currentTime);

      this.updateDspRouting();
    } catch (e) {
      console.warn('WebAudioPlayer: AudioContext initialization failed or not supported:', e);
    }
  }

  private updateDspRouting(): void {
    if (!this.gainNode || !this.audioContext) return;

    try {
      if (this.sourceNode) {
        this.sourceNode.disconnect();
        if (this.filterNode) {
          this.filterNode.disconnect();
        }

        if (this.dspFilterEnabled && this.filterNode) {
          this.sourceNode.connect(this.filterNode);
          this.filterNode.connect(this.gainNode);
        } else {
          this.sourceNode.connect(this.gainNode);
        }
      }

      if (this.analyserNode) {
        this.gainNode.connect(this.analyserNode);
        this.analyserNode.connect(this.audioContext.destination);
      } else {
        this.gainNode.connect(this.audioContext.destination);
      }
    } catch (e) {
      // In tests or edge disconnection cases
    }
  }

  public getAnalyser(): AnalyserNode | null {
    return this.analyserNode;
  }


  private handleEnded = (): void => {
    this.onEnded?.();
    this.onStateChange?.(false);
  };

  private handleTimeUpdate = (): void => {
    if (this.audio) {
      this.onTimeUpdate?.(this.audio.currentTime, this.audio.duration || 0);
    }
  };

  private handlePlay = (): void => {
    this.onStateChange?.(true);
  };

  private handlePause = (): void => {
    this.onStateChange?.(false);
  };

  private handleAudioError = (e: any): void => {
    this.onError?.(e);
  };

  public async playUrl(url: string, startTimeSec: number = 0): Promise<void> {
    if (this.audioContext && this.audioContext.state === 'suspended') {
      try {
        await this.audioContext.resume();
      } catch (err) {
        // Autoplay policy fallback
      }
    }

    if (this.currentUrl !== url) {
      this.currentUrl = url;
      this.audio.src = url;
      this.audio.playbackRate = this.playbackRate;
      this.audio.volume = this.volume;
      this.audio.currentTime = startTimeSec;
    } else if (startTimeSec > 0 && Math.abs(this.audio.currentTime - startTimeSec) > 0.5) {
      this.audio.currentTime = startTimeSec;
    }
    this.audio.volume = this.volume;

    try {
      await this.audio.play();
    } catch (err) {
      this.onError?.(err);
      throw err;
    }
  }

  public async play(): Promise<void> {
    if (this.audioContext && this.audioContext.state === 'suspended') {
      await this.audioContext.resume();
    }
    if (this.audio.play) {
      await this.audio.play();
    }
  }

  public pause(): void {
    if (this.audio.pause) {
      this.audio.pause();
    }
  }

  public stop(): void {
    if (this.audio.pause) {
      this.audio.pause();
    }
    if (this.audio.currentTime !== undefined) {
      this.audio.currentTime = 0;
    }
    this.onStateChange?.(false);
  }

  public seek(seconds: number): void {
    if (this.audio.currentTime !== undefined) {
      this.audio.currentTime = Math.max(0, seconds);
    }
  }

  /**
   * Resumes or initializes the Web Audio context (e.g. following user gesture).
   */
  public async resumeContext(): Promise<void> {
    if (!this.audioContext) {
      this.initAudioContext();
    }
    if (this.audioContext && this.audioContext.state === 'suspended') {
      try {
        await this.audioContext.resume();
      } catch (err) {
        // Autoplay policy fallback
      }
    }
  }

  private nextPlayTime: number = 0;

  /**
   * Plays a tagged binary audio frame `[0x01][slot: u8][i16 PCM LE mono 24kHz]`,
   * filtering by `expectedSlot` when provided and handling arbitrary byteOffset alignment.
   */
  public playTaggedPcmFrame(
    frame: ArrayBuffer | Uint8Array,
    expectedSlot?: number,
    sampleRate: number = 24000
  ): void {
    const bytes = frame instanceof Uint8Array ? frame : new Uint8Array(frame);
    if (bytes.byteLength < 4 || bytes[0] !== 0x01) return;

    const slot = bytes[1];
    if (expectedSlot !== undefined && slot !== expectedSlot) return;

    this.playPcmChunk(bytes.subarray(2), sampleRate);
  }

  /**
   * Plays a tagged low-bandwidth live frame `[0x03][slot: u8][G.711 μ-law mono 8kHz]`.
   */
  public playTaggedUlawFrame(
    frame: ArrayBuffer | Uint8Array,
    expectedSlot?: number,
    sampleRate: number = ULAW_SAMPLE_RATE
  ): void {
    const bytes = frame instanceof Uint8Array ? frame : new Uint8Array(frame);
    if (bytes.byteLength < 3 || bytes[0] !== 0x03) return;

    const slot = bytes[1];
    if (expectedSlot !== undefined && slot !== expectedSlot) return;

    this.playPcmChunk(ulawBytesToPcmBytes(bytes.subarray(2)), sampleRate);
  }

  /**
   * Plays live PCM 16-bit signed LE audio chunks (mono, 24000 Hz) with low latency scheduling.
   */
  public playPcmChunk(pcmData: ArrayBuffer | Uint8Array, sampleRate: number = 24000): void {
    if (!this.audioContext) {
      this.initAudioContext();
    }
    if (!this.audioContext) return;

    if (this.audioContext.state === 'suspended') {
      this.audioContext.resume().catch(() => {});
    }

    const bytes = pcmData instanceof Uint8Array ? pcmData : new Uint8Array(pcmData);
    const numSamples = Math.floor(bytes.byteLength / 2);
    if (numSamples === 0) return;

    const view = new DataView(bytes.buffer, bytes.byteOffset, numSamples * 2);

    let buffer: AudioBuffer;
    try {
      buffer = this.audioContext.createBuffer(1, numSamples, sampleRate);
    } catch {
      return;
    }

    const channel = buffer.getChannelData(0);
    for (let i = 0; i < numSamples; i++) {
      channel[i] = view.getInt16(i * 2, true) / 32768.0;
    }

    let source: AudioBufferSourceNode;
    try {
      source = this.audioContext.createBufferSource();
      source.buffer = buffer;
    } catch {
      return;
    }

    try {
      if (this.dspFilterEnabled && this.filterNode && this.gainNode) {
        source.connect(this.filterNode);
      } else if (this.gainNode) {
        source.connect(this.gainNode);
      } else {
        source.connect(this.audioContext.destination);
      }
    } catch {
      // Connect fallback
    }

    const now = this.audioContext.currentTime;
    // Keep a slightly deeper jitter buffer for WAN/WireGuard links, but resynchronize
    // when it grows beyond one second so latency does not accumulate indefinitely.
    if (this.nextPlayTime < now || this.nextPlayTime > now + 1.0) {
      this.nextPlayTime = now + 0.06;
    }

    try {
      source.start(this.nextPlayTime);
      this.nextPlayTime += buffer.duration;
    } catch {
      // ignore
    }
  }

  public setVolume(volume: number): void {
    const clamped = Math.max(0, Math.min(1, volume));
    this.volume = clamped;
    if (this.gainNode && this.audioContext) {
      this.gainNode.gain.setValueAtTime(clamped, this.audioContext.currentTime);
    }
    if (this.audio) {
      this.audio.volume = clamped;
    }
  }

  public getVolume(): number {
    return this.volume;
  }

  public setPlaybackRate(rate: number): void {
    this.playbackRate = rate;
    if (this.audio) {
      this.audio.playbackRate = rate;
    }
  }

  public getPlaybackRate(): number {
    return this.playbackRate;
  }

  public setDspFilter(enabled: boolean): void {
    this.dspFilterEnabled = enabled;
    this.updateDspRouting();
  }

  public getDspFilter(): boolean {
    return this.dspFilterEnabled;
  }

  public getCurrentTime(): number {
    return this.audio?.currentTime ?? 0;
  }

  public getDuration(): number {
    return this.audio?.duration ?? 0;
  }

  public getIsPlaying(): boolean {
    return this.audio ? !this.audio.paused && !this.audio.ended : false;
  }

  public destroy(): void {
    if (this.audio) {
      this.audio.pause?.();
      if (this.audio.removeEventListener) {
        this.audio.removeEventListener('ended', this.handleEnded);
        this.audio.removeEventListener('timeupdate', this.handleTimeUpdate);
        this.audio.removeEventListener('play', this.handlePlay);
        this.audio.removeEventListener('pause', this.handlePause);
        this.audio.removeEventListener('error', this.handleAudioError);
      }
      this.audio.src = '';
    }

    if (this.audioContext && this.audioContext.state !== 'closed') {
      try {
        this.audioContext.close();
      } catch (err) {
        // ignore
      }
    }
    this.audioContext = null;
    this.sourceNode = null;
    this.filterNode = null;
    this.gainNode = null;
  }
}
