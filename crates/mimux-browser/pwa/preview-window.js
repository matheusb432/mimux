const returnLink = document.querySelector('[data-preview-return]');
const preview = document.querySelector('iframe');

if (preview && window.location.hash) {
  preview.src += window.location.hash;
}

if (returnLink && window.top === window) {
  returnLink.target = '_self';
  returnLink.addEventListener('click', (event) => {
    event.preventDefault();
    window.close();
    setTimeout(() => window.location.assign(returnLink.href), 0);
  });
}
