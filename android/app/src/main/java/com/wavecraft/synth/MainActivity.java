package com.wavecraft.synth;

import android.Manifest;
import android.app.NativeActivity;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.net.Uri;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;
import android.media.midi.MidiDevice;
import android.media.midi.MidiDeviceInfo;
import android.media.midi.MidiManager;
import android.media.midi.MidiOutputPort;
import android.media.midi.MidiReceiver;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.Settings;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelUuid;
import android.view.WindowManager;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * Hosts the synth (written in Rust, loaded as libwavecraft.so) and connects MIDI keyboards:
 * USB keyboards and paired MIDI devices through the system MIDI service, and Bluetooth LE
 * MIDI keyboards found with a short scan. Every MIDI message is handed to the synth.
 */
public class MainActivity extends NativeActivity {
    /** The standard Bluetooth LE MIDI service. */
    private static final ParcelUuid BLE_MIDI_SERVICE = ParcelUuid.fromString("03B80E5A-EDE8-4B33-A751-6CE34EC4C700");

    private static native void nativeOnMidi(byte[] data, int offset, int count);

    // NativeActivity opens libwavecraft.so in a way Java can't see, so native methods declared
    // here (nativeOnMidi) were not found and the first MIDI key press closed the app.
    // Loading the library through Java as well makes them visible (the same file is shared).
    static volatile String nativeNote = "";
    static {
        try {
            System.loadLibrary("wavecraft");
        } catch (Throwable t) {
            nativeNote = "MIDI input unavailable: " + t;
        }
    }

    final Handler handler = new Handler(Looper.getMainLooper());
    MidiManager midi;
    private final List<MidiDevice> devices = Collections.synchronizedList(new ArrayList<>());
    private final List<MidiOutputPort> ports = Collections.synchronizedList(new ArrayList<>());
    final Set<String> opened = Collections.synchronizedSet(new HashSet<>());
    final List<String> names = Collections.synchronizedList(new ArrayList<>());
    volatile String scanNote = "";
    private BluetoothLeScanner scanner;
    private ScanCallback scanCallback;

    // Named static classes instead of anonymous ones: Java 21 compilers mark anonymous-class
    // constructors in a way the Android dexer in build-tools 34 can't read.
    static final class MidiIn extends MidiReceiver {
        @Override
        public void onSend(byte[] msg, int offset, int count, long timestamp) {
            // a failure here runs on the MIDI thread, where it would close the whole app
            try {
                nativeOnMidi(msg, offset, count);
            } catch (Throwable t) {
                nativeNote = "MIDI input failed: " + t;
            }
        }
    }

    static final class DeviceWatch extends MidiManager.DeviceCallback {
        private final MainActivity a;
        DeviceWatch(MainActivity a) { this.a = a; }
        @Override
        public void onDeviceAdded(MidiDeviceInfo info) { a.openInfo(info); }
        @Override
        public void onDeviceRemoved(MidiDeviceInfo info) {
            a.opened.remove(key(info));
            a.names.remove(label(info));
        }
    }

    static final class BleFinder extends ScanCallback {
        private final MainActivity a;
        BleFinder(MainActivity a) { this.a = a; }
        @Override
        public void onScanResult(int type, ScanResult result) { a.onBleFound(result.getDevice()); }
    }

    private final MidiReceiver receiver = new MidiIn();

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (getPackageManager().hasSystemFeature(PackageManager.FEATURE_MIDI)) {
            midi = (MidiManager) getSystemService(Context.MIDI_SERVICE);
        }
        if (midi != null) {
            midi.registerDeviceCallback(new DeviceWatch(this), handler);
        }
        askPermissions();
        rescanMidi();
    }

    private void askPermissions() {
        List<String> need = new ArrayList<>();
        if (Build.VERSION.SDK_INT >= 31) {
            if (checkSelfPermission(Manifest.permission.BLUETOOTH_SCAN) != PackageManager.PERMISSION_GRANTED) need.add(Manifest.permission.BLUETOOTH_SCAN);
            if (checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED) need.add(Manifest.permission.BLUETOOTH_CONNECT);
        } else if (checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED) {
            need.add(Manifest.permission.ACCESS_FINE_LOCATION);
        }
        if (!need.isEmpty()) requestPermissions(need.toArray(new String[0]), 7);
    }

    private static String key(MidiDeviceInfo info) { return "id" + info.getId(); }

    private static String label(MidiDeviceInfo info) {
        Bundle p = info.getProperties();
        String n = p.getString(MidiDeviceInfo.PROPERTY_NAME);
        if (n == null) n = p.getString(MidiDeviceInfo.PROPERTY_PRODUCT);
        if (n == null) n = "MIDI device";
        String kind = info.getType() == MidiDeviceInfo.TYPE_BLUETOOTH ? " (Bluetooth)" : info.getType() == MidiDeviceInfo.TYPE_USB ? " (USB)" : "";
        return n + kind;
    }

    void openInfo(MidiDeviceInfo info) {
        if (midi == null || info.getOutputPortCount() == 0) return;
        if (!opened.add(key(info))) return;
        midi.openDevice(info, this::attach, handler);
    }

    /** Listen to every output port of an opened device (its keys, knobs and wheels). */
    void attach(MidiDevice dev) {
        if (dev == null) return;
        devices.add(dev);
        MidiDeviceInfo info = dev.getInfo();
        for (int i = 0; i < info.getOutputPortCount(); i++) {
            MidiOutputPort port = dev.openOutputPort(i);
            if (port != null) {
                port.connect(receiver);
                ports.add(port);
            }
        }
        String l = label(info);
        if (!names.contains(l)) names.add(l);
        scanNote = "";
    }

    /** Called from the synth: open every MIDI device the system knows. */
    public void rescanMidi() {
        runOnUiThread(() -> {
            if (midi == null) return;
            for (MidiDeviceInfo info : midi.getDevices()) openInfo(info);
        });
    }

    /** Called from the synth: look for Bluetooth LE MIDI keyboards for 10 seconds. */
    public void startBleScan() {
        runOnUiThread(() -> {
            askPermissions();
            if (midi == null) { scanNote = "This phone has no MIDI support."; return; }
            BluetoothManager bm = (BluetoothManager) getSystemService(Context.BLUETOOTH_SERVICE);
            BluetoothAdapter ad = bm == null ? null : bm.getAdapter();
            if (ad == null || !ad.isEnabled()) { scanNote = "Switch Bluetooth on, then try again."; return; }
            try {
                scanner = ad.getBluetoothLeScanner();
                if (scanner == null) { scanNote = "Bluetooth LE is not available."; return; }
                if (scanCallback != null) scanner.stopScan(scanCallback);
                scanCallback = new BleFinder(this);
                List<ScanFilter> filters = new ArrayList<>();
                filters.add(new ScanFilter.Builder().setServiceUuid(BLE_MIDI_SERVICE).build());
                ScanSettings settings = new ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build();
                scanner.startScan(filters, settings, scanCallback);
                scanNote = "Looking for Bluetooth MIDI keyboards...";
                handler.postDelayed(() -> {
                    try { if (scanner != null && scanCallback != null) scanner.stopScan(scanCallback); } catch (SecurityException ignored) { }
                    if (names.isEmpty()) scanNote = "No Bluetooth MIDI keyboard found. Put it in pairing mode and try again.";
                }, 10000);
            } catch (SecurityException e) {
                scanNote = "Allow the Bluetooth permission for Klarum 2, then try again.";
            }
        });
    }

    /** A Bluetooth LE MIDI keyboard answered the scan: connect to it once. */
    void onBleFound(BluetoothDevice d) {
        final String k = "ble" + d.getAddress();
        if (!opened.add(k)) return;
        scanNote = "Connecting to Bluetooth keyboard...";
        midi.openBluetoothDevice(d, dev -> {
            if (dev == null) { opened.remove(k); scanNote = "Could not connect. Try again."; return; }
            attach(dev);
        }, handler);
    }

    /** Called from the synth: one line per connected device, then any message. */
    public String getMidiStatus() {
        StringBuilder sb = new StringBuilder();
        synchronized (names) { for (String n : names) sb.append(n).append('\n'); }
        if (!scanNote.isEmpty()) sb.append("[").append(scanNote).append("]\n");
        if (!nativeNote.isEmpty()) sb.append("[").append(nativeNote).append("]\n");
        return sb.toString();
    }

    /** Called from the synth: where presets and wavetables are kept (visible over USB). */
    public String getUserFolder() {
        File f = getExternalFilesDir(null);
        if (f == null) f = getFilesDir();
        return f.getAbsolutePath();
    }

    // ------------------------------------------------------------ loading preset files

    private static final int PICK_FILES = 41;
    private static final int PICK_FOLDER = 42;
    /** Bumped each time a copy finishes (the synth watches it and lists the new presets). */
    volatile int importDone = 0;
    volatile String importNote = "";
    volatile String importFirst = "";

    /** Called from the synth: let the person pick preset files (any number). Returns "ok". */
    public String pickPresetFiles() {
        importNote = "Opening the file picker...";
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
            anywhere(i);
            try {
                startActivityForResult(i, PICK_FILES);
            } catch (Exception e) {
                // some phones only offer the older "get content" picker
                Intent g = new Intent(Intent.ACTION_GET_CONTENT);
                g.addCategory(Intent.CATEGORY_OPENABLE);
                g.setType("*/*");
                g.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                try { startActivityForResult(Intent.createChooser(g, "Pick preset files"), PICK_FILES); }
                catch (Exception e2) { importNote = "This phone has no file picker (" + e2 + ")."; }
            }
        });
        return "ok";
    }

    /** Called from the synth: let the person pick a whole preset library folder. Returns "ok". */
    public String pickPresetFolder() {
        importNote = "Opening the folder picker...";
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            i.putExtra("android.content.extra.SHOW_ADVANCED", true);
            try { startActivityForResult(i, PICK_FOLDER); } catch (Exception e) { importNote = "This phone has no folder picker (" + e + ")."; }
        });
        return "ok";
    }

    /** Let the picker browse every folder: show the phone's own storage and start in Downloads. */
    private static void anywhere(Intent i) {
        i.putExtra("android.content.extra.SHOW_ADVANCED", true);
        i.putExtra("android.content.extra.FANCY", true);
        i.putExtra("android.provider.extra.SHOW_ADVANCED", true);
        if (Build.VERSION.SDK_INT >= 26) {
            i.putExtra(DocumentsContract.EXTRA_INITIAL_URI,
                Uri.parse("content://com.android.externalstorage.documents/document/primary%3ADownload"));
        }
    }

    /** Called from the synth: "yes" when the app may read files in any folder. */
    public String storageAccess() {
        if (Build.VERSION.SDK_INT >= 30) return Environment.isExternalStorageManager() ? "yes" : "no";
        return checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED ? "yes" : "no";
    }

    /** Called from the synth: ask for access to files in any folder. */
    public String askStorageAccess() {
        runOnUiThread(() -> {
            if (Build.VERSION.SDK_INT >= 30) {
                try {
                    Intent i = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:" + getPackageName()));
                    startActivity(i);
                } catch (Exception e) {
                    try { startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION)); }
                    catch (Exception e2) { importNote = "Could not open the setting (" + e2 + ")."; }
                }
            } else {
                requestPermissions(new String[] { Manifest.permission.READ_EXTERNAL_STORAGE }, 8);
            }
        });
        return "ok";
    }

    /** Called from the synth: open another app (BlobTune). "ok", or "missing" when it isn't installed. */
    public String openApp(String pkg) {
        try {
            Intent i = getPackageManager().getLaunchIntentForPackage(pkg);
            if (i == null) return "missing";
            i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            runOnUiThread(() -> {
                try { startActivity(i); } catch (Exception ignored) { }
            });
            return "ok";
        } catch (Exception e) {
            return "error: " + e;
        }
    }

    /** Called from the synth: the phone's main storage folder. */
    public String storageRoot() {
        return Environment.getExternalStorageDirectory().getAbsolutePath();
    }

    /** Called from the synth: "<count>|<first copied preset>|<message>". */
    public String getImportState() {
        return importDone + "|" + importFirst + "|" + importNote;
    }

    // ------------------------------------------------------------ studio: microphone and audio files

    private static final int PICK_AUDIO = 43;
    /** Bumped each time picked audio files have been copied into Import/AudioFiles. */
    volatile int audioDone = 0;
    volatile String audioNote = "";

    /** Called from the synth: "granted" when the microphone may be used; otherwise asks and returns "asked". */
    public String askMic() {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) return "granted";
        runOnUiThread(() -> requestPermissions(new String[] { Manifest.permission.RECORD_AUDIO }, 10));
        return "asked";
    }

    /** Called from the synth: let the person pick audio files to put in the studio. Returns "ok". */
    public String pickAudioFiles() {
        audioNote = "Opening the file picker...";
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            i.putExtra(Intent.EXTRA_MIME_TYPES, new String[] { "audio/*", "application/ogg", "video/mp4" });
            i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
            anywhere(i);
            try {
                startActivityForResult(i, PICK_AUDIO);
            } catch (Exception e) {
                Intent g = new Intent(Intent.ACTION_GET_CONTENT);
                g.addCategory(Intent.CATEGORY_OPENABLE);
                g.setType("audio/*");
                g.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                try { startActivityForResult(Intent.createChooser(g, "Pick audio files"), PICK_AUDIO); }
                catch (Exception e2) { audioNote = "This phone has no file picker (" + e2 + ")."; }
            }
        });
        return "ok";
    }

    // ------------------------------------------------------------ progression / MIDI files

    private static final int PICK_DOCS = 44;
    volatile int docDone = 0;
    volatile String docNote = "";

    /** Called from the synth: pick chord progression (.klprog.json) or MIDI files. Returns "ok". */
    public String pickDocFiles() {
        docNote = "Opening the file picker...";
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
            anywhere(i);
            try { startActivityForResult(i, PICK_DOCS); }
            catch (Exception e) { docNote = "This phone has no file picker (" + e + ")."; }
        });
        return "ok";
    }

    /** Called from the synth: "<count>|<message>". */
    public String getDocState() {
        return docDone + "|" + docNote;
    }

    private void copyDocs(Intent data) {
        copyPicked(data, new File(new File(getUserFolder(), "Import"), "DocFiles"));
        docNote = "Copied.";
        docDone++;
    }

    /** Copy every picked file into a folder (keeping their names). */
    private int copyPicked(Intent data, File dest) {
        dest.mkdirs();
        int n = 0;
        List<Uri> uris = new ArrayList<>();
        ClipData clip = data.getClipData();
        if (clip != null) for (int k = 0; k < clip.getItemCount(); k++) uris.add(clip.getItemAt(k).getUri());
        else if (data.getData() != null) uris.add(data.getData());
        for (Uri u : uris) {
            String name = null;
            try (Cursor c = getContentResolver().query(u, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null)) {
                if (c != null && c.moveToFirst()) name = c.getString(0);
            } catch (Exception ignored) { }
            if (name == null) name = "file" + n;
            name = name.replace('/', '_');
            try (InputStream in = getContentResolver().openInputStream(u); OutputStream out = new FileOutputStream(new File(dest, name))) {
                if (in == null) continue;
                pipe(in, out);
                n++;
            } catch (Exception ignored) { }
        }
        return n;
    }

    /** Called from the synth: "<count>|<message>". */
    public String getAudioState() {
        return audioDone + "|" + audioNote;
    }

    private void copyAudio(Intent data) {
        File dest = new File(new File(getUserFolder(), "Import"), "AudioFiles");
        dest.mkdirs();
        int n = 0;
        try {
            List<Uri> uris = new ArrayList<>();
            ClipData clip = data.getClipData();
            if (clip != null) for (int k = 0; k < clip.getItemCount(); k++) uris.add(clip.getItemAt(k).getUri());
            else if (data.getData() != null) uris.add(data.getData());
            for (Uri u : uris) {
                String name = null;
                try (Cursor c = getContentResolver().query(u, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null)) {
                    if (c != null && c.moveToFirst()) name = c.getString(0);
                } catch (Exception ignored) { }
                if (name == null) name = "audio" + n;
                name = name.replace('/', '_');
                try (InputStream in = getContentResolver().openInputStream(u); OutputStream out = new FileOutputStream(new File(dest, name))) {
                    if (in == null) continue;
                    pipe(in, out);
                }
                n++;
            }
            audioNote = "Copied " + n + " audio file(s).";
        } catch (Exception e) {
            audioNote = "Could not copy the files: " + e.getMessage();
        }
        audioDone++;
    }

    @Override
    protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req == PICK_DOCS) {
            if (res != RESULT_OK || data == null) { docNote = "Nothing was picked."; return; }
            new Thread(() -> copyDocs(data)).start();
            return;
        }
        if (req == PICK_AUDIO) {
            if (res != RESULT_OK || data == null) { audioNote = "Nothing was picked."; return; }
            audioNote = "Copying audio files...";
            new Thread(() -> copyAudio(data)).start();
            return;
        }
        if (req != PICK_FILES && req != PICK_FOLDER) return;
        if (res != RESULT_OK || data == null) { importNote = "Nothing was picked."; return; }
        importNote = "Copying preset files...";
        new Thread(new Copier(this, req == PICK_FOLDER, data)).start();
    }

    /** Copies picked preset files (and a library's wavetables) into the app's Import folder. */
    static final class Copier implements Runnable {
        private final MainActivity a;
        private final boolean folder;
        private final Intent data;
        private int presets = 0, other = 0;
        private String first = "";
        Copier(MainActivity a, boolean folder, Intent data) { this.a = a; this.folder = folder; this.data = data; }

        @Override
        public void run() {
            File imp = new File(a.getUserFolder(), "Import");
            try {
                if (folder) {
                    Uri tree = data.getData();
                    walk(tree, DocumentsContract.getTreeDocumentId(tree), imp, false, 0);
                } else {
                    List<Uri> uris = new ArrayList<>();
                    ClipData clip = data.getClipData();
                    if (clip != null) for (int k = 0; k < clip.getItemCount(); k++) uris.add(clip.getItemAt(k).getUri());
                    else if (data.getData() != null) uris.add(data.getData());
                    File dest = new File(imp, "Presets/Loaded");
                    for (Uri u : uris) {
                        String name = displayName(u);
                        if (isPreset(name)) copy(u, new File(dest, name), true);
                        else if (name.toLowerCase().endsWith(".wav")) copy(u, new File(imp, "Tables/Loaded/" + name), false);
                        else if (isPack(name)) { copy(u, new File(imp, "PackFiles/" + name), false); packs++; }
                    }
                }
                if (packs > 0 && presets == 0) a.importNote = "Installing " + packs + " preset pack(s)...";
                else a.importNote = presets == 0
                    ? "No preset files or packs were in what you picked (.SerumPreset, .zip, .SerumPack, .klarumpack)."
                    : "Copied " + presets + " preset file(s)" + (other > 0 ? " and " + other + " wavetable(s)." : ".");
            } catch (Exception e) {
                a.importNote = "Could not copy the files: " + e.getMessage();
            }
            a.importFirst = first;
            a.importDone++;
        }

        private static boolean isPreset(String n) { return n != null && n.toLowerCase().endsWith(".serumpreset"); }
        private static boolean isPack(String n) {
            if (n == null) return false;
            String l = n.toLowerCase();
            return l.endsWith(".zip") || l.endsWith(".serumpack") || l.endsWith(".klarumpack") || l.endsWith(".fxp");
        }
        private int packs = 0;

        private String displayName(Uri u) {
            String n = null;
            try (Cursor c = a.getContentResolver().query(u, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null)) {
                if (c != null && c.moveToFirst()) n = c.getString(0);
            } catch (Exception ignored) { }
            if (n == null) n = u.getLastPathSegment();
            return n == null ? "preset" : n.replace('/', '_');
        }

        /** Copy every preset file in the folder, and WAV files inside folders named Tables. */
        private void walk(Uri tree, String docId, File dest, boolean inTables, int depth) throws Exception {
            if (depth > 10) return;
            Uri kids = DocumentsContract.buildChildDocumentsUriUsingTree(tree, docId);
            String[] cols = { DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME, DocumentsContract.Document.COLUMN_MIME_TYPE };
            List<String[]> rows = new ArrayList<>();
            try (Cursor c = a.getContentResolver().query(kids, cols, null, null, null)) {
                while (c != null && c.moveToNext()) rows.add(new String[] { c.getString(0), c.getString(1), c.getString(2) });
            }
            for (String[] r : rows) {
                String name = r[1] == null ? "" : r[1].replace('/', '_');
                if (DocumentsContract.Document.MIME_TYPE_DIR.equals(r[2])) {
                    walk(tree, r[0], new File(dest, name), inTables || name.equalsIgnoreCase("Tables"), depth + 1);
                } else if (isPreset(name)) {
                    copy(DocumentsContract.buildDocumentUriUsingTree(tree, r[0]), new File(dest, name), true);
                } else if (inTables && name.toLowerCase().endsWith(".wav")) {
                    copy(DocumentsContract.buildDocumentUriUsingTree(tree, r[0]), new File(dest, name), false);
                }
            }
        }

        private void copy(Uri from, File to, boolean preset) throws Exception {
            File dir = to.getParentFile();
            if (dir != null) dir.mkdirs();
            ContentResolver cr = a.getContentResolver();
            try (InputStream in = cr.openInputStream(from); OutputStream out = new FileOutputStream(to)) {
                if (in == null) return;
                byte[] buf = new byte[65536];
                int n;
                while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            }
            if (preset) {
                presets++;
                if (first.isEmpty()) first = to.getAbsolutePath();
            } else {
                other++;
            }
            a.importNote = "Copying... " + presets + " preset file(s), " + other + " wavetable(s)";
        }
    }

    // ------------------------------------------------------------ exported recordings

    /** Folder inside Downloads that exports are copied to. */
    static final String DOWNLOAD_FOLDER = "Klarum 2";

    private static void pipe(InputStream in, OutputStream out) throws java.io.IOException {
        byte[] buf = new byte[65536];
        int n;
        while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
    }

    /**
     * Called from the synth: copy an exported file into Download/Klarum 2 so the Files app and
     * other apps can see it. Returns where it went, or "error: why".
     */
    public String saveToDownloads(String path, String name, String mime) {
        try {
            File src = new File(path);
            if (Build.VERSION.SDK_INT >= 29) {
                android.content.ContentValues v = new android.content.ContentValues();
                v.put(android.provider.MediaStore.MediaColumns.DISPLAY_NAME, name);
                v.put(android.provider.MediaStore.MediaColumns.MIME_TYPE, mime);
                v.put(android.provider.MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/" + DOWNLOAD_FOLDER);
                v.put(android.provider.MediaStore.MediaColumns.IS_PENDING, 1);
                ContentResolver cr = getContentResolver();
                Uri uri = cr.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI, v);
                if (uri == null) return "error: Android would not create the file in Downloads.";
                try (InputStream in = new java.io.FileInputStream(src); OutputStream out = cr.openOutputStream(uri)) {
                    if (out == null) return "error: Android would not open the file in Downloads.";
                    pipe(in, out);
                }
                v.clear();
                v.put(android.provider.MediaStore.MediaColumns.IS_PENDING, 0);
                cr.update(uri, v, null, null);
                // Android may have renamed it (e.g. "Take 1 (1).wav") when the name was taken
                String shown = name;
                try (Cursor c = cr.query(uri, new String[] { android.provider.MediaStore.MediaColumns.DISPLAY_NAME }, null, null, null)) {
                    if (c != null && c.moveToFirst()) shown = c.getString(0);
                } catch (Exception ignored) { }
                return "Download/" + DOWNLOAD_FOLDER + "/" + shown;
            }
            if (checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED) {
                runOnUiThread(() -> requestPermissions(new String[] { Manifest.permission.WRITE_EXTERNAL_STORAGE }, 9));
                return "error: allow storage access when Android asks, then press To Downloads again.";
            }
            File dir = new File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), DOWNLOAD_FOLDER);
            dir.mkdirs();
            String base = name, ext = "";
            int dot = name.lastIndexOf('.');
            if (dot > 0) { base = name.substring(0, dot); ext = name.substring(dot); }
            File dst = new File(dir, name);
            for (int i = 2; dst.exists(); i++) dst = new File(dir, base + " (" + i + ")" + ext);
            try (InputStream in = new java.io.FileInputStream(src); OutputStream out = new FileOutputStream(dst)) {
                pipe(in, out);
            }
            return "Download/" + DOWNLOAD_FOLDER + "/" + dst.getName();
        } catch (Exception e) {
            return "error: " + e;
        }
    }

    /** Called from the synth: open the share sheet for an exported file (LINE, Drive, e-mail...). */
    public String shareFile(String path, String mime) {
        final File f = new File(path);
        if (!f.isFile()) return "error: the file is gone.";
        runOnUiThread(() -> {
            try {
                Uri uri = ShareProvider.uriFor(f.getName());
                Intent i = new Intent(Intent.ACTION_SEND);
                i.setType(mime);
                i.putExtra(Intent.EXTRA_STREAM, uri);
                i.putExtra(Intent.EXTRA_TITLE, f.getName());
                i.setClipData(ClipData.newRawUri(f.getName(), uri));
                i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                startActivity(Intent.createChooser(i, "Share " + f.getName()));
            } catch (Exception e) {
                scanNote = "Could not share: " + e;
            }
        });
        return "ok";
    }

    @Override
    protected void onDestroy() {
        synchronized (ports) { for (MidiOutputPort p : ports) { try { p.close(); } catch (Exception ignored) { } } }
        synchronized (devices) { for (MidiDevice d : devices) { try { d.close(); } catch (Exception ignored) { } } }
        super.onDestroy();
    }
}
