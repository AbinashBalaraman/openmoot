/* Runs before stylesheets, also when storage is denied. Saved mode is not the resolved mode. */
(function () {
  'use strict';
  var html = document.documentElement, pref;
  try { pref = JSON.parse(localStorage.getItem('openmoot.chat-theme.v1')); } catch (_) {}
  var mode = pref && ['light','dark','system'].includes(pref.mode) ? pref.mode : 'system';
  var accent = pref && ['ocean','green','plum','amber'].includes(pref.accent) ? pref.accent : 'ocean';
  var scheme = mode === 'system' ? (window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light') : mode;
  html.dataset.mootMode = mode;
  html.dataset.mootAccent = accent;
  html.dataset.omScheme = scheme;
  var chrome = document.querySelector('meta[name="theme-color"]');
  if (chrome) chrome.content = scheme === 'dark' ? '#171f30' : '#ffffff';
}());
