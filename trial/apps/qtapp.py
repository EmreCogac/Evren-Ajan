import sys
from PyQt6.QtWidgets import (QApplication, QWidget, QVBoxLayout, QLineEdit, QPushButton,
                             QPlainTextEdit, QMessageBox, QListWidget)

def log(*a):
    print("QT", *a, flush=True)

app = QApplication(sys.argv)
w = QWidget()
w.setWindowTitle("Deneme Qt")
box = QVBoxLayout(w)

def add(name, widget):
    widget.setAccessibleName(name)
    box.addWidget(widget)
    return widget

name = add("Ad", QLineEdit())
name.textChanged.connect(lambda t: log("Ad changed:", t[:30]))
secret = add("Parola", QLineEdit("GizliParola123"))
secret.setEchoMode(QLineEdit.EchoMode.Password)
secret.textChanged.connect(lambda t: log("password changed, len", len(t)))
add("Acik parola", QLineEdit("GorunurSir456"))
add("Metin", QPlainTextEdit("\n".join(f"satir {i}" for i in range(2000))))
save = add("Kaydet", QPushButton("Kaydet"))
save.clicked.connect(lambda: log("saved"))

def dialog():
    log("dialog open")
    QMessageBox.information(w, "Onay", "Onay kutusu")
    log("dialog closed")

opener = add("Kutu", QPushButton("Kutu"))
opener.clicked.connect(dialog)
lst = add("Liste", QListWidget())
lst.addItems([f"Kayit {i}" for i in range(1000)])
w.show()
name.setFocus()
app.exec()
