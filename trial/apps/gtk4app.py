import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, GLib

def log(*a):
    print("GTK4", *a, flush=True)

def build(app):
    w = Gtk.ApplicationWindow(application=app, title="Deneme GTK4")
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
    w.set_child(box)

    def labelled(name, widget):
        widget.update_property([Gtk.AccessibleProperty.LABEL], [name])
        box.append(widget)
        return widget

    name = labelled("Ad", Gtk.Entry())
    name.connect("changed", lambda e: log("Ad changed:", e.get_text()[:30]))
    secret = labelled("Parola", Gtk.PasswordEntry())
    secret.set_text("GizliParola123")
    hidden = labelled("Parola2", Gtk.Entry())
    hidden.set_visibility(False)
    hidden.set_text("GizliParola789")
    shown = labelled("Acik parola", Gtk.Entry())
    shown.set_text("GorunurSir456")
    tv = Gtk.TextView()
    tv.get_buffer().set_text("\n".join(f"satir {i}" for i in range(2000)))
    tv.set_size_request(300, 80)
    sw = Gtk.ScrolledWindow(min_content_height=80)
    sw.set_child(tv)
    box.append(sw)
    save = labelled("Kaydet", Gtk.Button(label="Kaydet"))
    save.connect("clicked", lambda *_: log("saved"))
    w.present()
    name.grab_focus()

app = Gtk.Application(application_id="tr.deneme.gtk4")
app.connect("activate", build)
app.run([])
