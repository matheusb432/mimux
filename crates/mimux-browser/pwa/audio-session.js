function usePlaybackSession() {
  try {
    if (navigator.audioSession) navigator.audioSession.type = 'playback';
  } catch (error) {
    console.warn('Could not select the playback audio session', error);
  }
}

// WebKit ignores audioSession changes inside opaque preview frames.
usePlaybackSession();
window.addEventListener('pageshow', usePlaybackSession);
document.addEventListener('visibilitychange', () => {
  if (!document.hidden) usePlaybackSession();
});
