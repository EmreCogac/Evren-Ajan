import gi, sys
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, GLib

def log(*a):
    print("GTK3", *a, flush=True)

w = Gtk.Window(title="Deneme GTK3")
w.connect("destroy", Gtk.main_quit)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
w.add(box)

def labelled(name, widget):
    widget.get_accessible().set_name(name)
    box.pack_start(widget, False, False, 0)
    return widget

name = labelled("Ad", Gtk.Entry())
name.connect("changed", lambda e: log("Ad changed:", e.get_text()[:30]))
secret = labelled("Parola", Gtk.Entry())
secret.set_visibility(False)
secret.set_text("GizliParola123")
secret.connect("changed", lambda e: log("password changed, len", len(e.get_text())))
shown = labelled("Acik parola", Gtk.Entry())
shown.set_text("GorunurSir456")
tv = Gtk.TextView()
tv.get_buffer().set_text("\n".join(f"satir {i}" for i in range(2000)))
tv.get_accessible().set_name("Metin")
sw = Gtk.ScrolledWindow()
sw.add(tv)
sw.set_size_request(300, 80)
box.pack_start(sw, False, False, 0)
save = labelled("Kaydet", Gtk.Button(label="Kaydet"))
save.connect("clicked", lambda *_: log("saved"))
temp = labelled("Gecici", Gtk.Button(label="Gecici"))
temp.connect("clicked", lambda *_: log("STALE BUTTON CLICKED"))
remove = labelled("Kaldir", Gtk.Button(label="Kaldir"))
remove.connect("clicked", lambda *_: (box.remove(temp), log("removed")))

def open_dialog(*_):
    d = Gtk.MessageDialog(transient_for=w, modal=True, buttons=Gtk.ButtonsType.OK, text="Onay kutusu")
    log("dialog open")
    d.run()
    d.destroy()
    log("dialog closed")

opener = labelled("Kutu", Gtk.Button(label="Kutu"))
opener.connect("clicked", open_dialog)
def open_plain(*_):
    d = Gtk.MessageDialog(transient_for=w, modal=True, buttons=Gtk.ButtonsType.OK, text="Onay kutusu 2")
    d.connect("response", lambda *_: (log("dialog2 closed"), d.destroy()))
    d.show()
    log("dialog2 open")

opener2 = labelled("Kutu2", Gtk.Button(label="Kutu2"))
opener2.connect("clicked", open_plain)
store = Gtk.ListStore(str)
for i in range(1000):
    store.append([f"Kayit {i}"])
tree = Gtk.TreeView(model=store)
tree.append_column(Gtk.TreeViewColumn("Ad", Gtk.CellRendererText(), text=0))
sw2 = Gtk.ScrolledWindow()
sw2.add(tree)
sw2.set_size_request(300, 90)
box.pack_start(sw2, False, False, 0)
w.show_all()
name.grab_focus()
Gtk.main()
